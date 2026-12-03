#include "oled.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "board_xh_s3e_ai.h"
#include "driver/i2c.h"
#include "font5x7.h"
#include "esp_check.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

static const char *TAG = "oled";

static uint8_t s_fb[128 * 64 / 8];
static SemaphoreHandle_t s_lock;

static void flush_unlocked(void);
static void fill_rect(int x, int y, int w, int h, bool on);
static void draw_text_centered(const char *text, int y);

static esp_err_t write_cmd(uint8_t cmd) {
    i2c_cmd_handle_t link = i2c_cmd_link_create();
    i2c_master_start(link);
    i2c_master_write_byte(link, (BOARD_OLED_I2C_ADDR << 1) | I2C_MASTER_WRITE, true);
    i2c_master_write_byte(link, 0x00, true);
    i2c_master_write_byte(link, cmd, true);
    i2c_master_stop(link);
    esp_err_t err = i2c_master_cmd_begin(I2C_NUM_0, link, pdMS_TO_TICKS(1000));
    i2c_cmd_link_delete(link);
    return err;
}

static esp_err_t write_data(const uint8_t *data, size_t len) {
    i2c_cmd_handle_t link = i2c_cmd_link_create();
    i2c_master_start(link);
    i2c_master_write_byte(link, (BOARD_OLED_I2C_ADDR << 1) | I2C_MASTER_WRITE, true);
    i2c_master_write_byte(link, 0x40, true);
    i2c_master_write(link, data, len, true);
    i2c_master_stop(link);
    esp_err_t err = i2c_master_cmd_begin(I2C_NUM_0, link, pdMS_TO_TICKS(1000));
    i2c_cmd_link_delete(link);
    return err;
}

esp_err_t oled_init(void) {
    i2c_config_t conf = {
        .mode = I2C_MODE_MASTER,
        .sda_io_num = BOARD_OLED_SDA_GPIO,
        .scl_io_num = BOARD_OLED_SCL_GPIO,
        .sda_pullup_en = GPIO_PULLUP_ENABLE,
        .scl_pullup_en = GPIO_PULLUP_ENABLE,
        .master.clk_speed = 400000,
    };
    ESP_RETURN_ON_ERROR(i2c_param_config(I2C_NUM_0, &conf), TAG, "i2c_param_config");
    ESP_RETURN_ON_ERROR(i2c_driver_install(I2C_NUM_0, I2C_MODE_MASTER, 0, 0, 0), TAG,
                        "i2c_driver_install");

    static const uint8_t init_cmds[] = {
        0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0x8D, 0x14, 0x20, 0x00,
        0xA1, 0xC8, 0xDA, 0x12, 0x81, 0xCF, 0xD9, 0xF1, 0xDB, 0x40, 0xA4, 0xA6,
        0x2E, 0xAF,
    };
    for (size_t i = 0; i < sizeof(init_cmds); i++) {
        ESP_RETURN_ON_ERROR(write_cmd(init_cmds[i]), TAG, "oled init cmd 0x%02x",
                            init_cmds[i]);
    }
    s_lock = xSemaphoreCreateMutex();
    memset(s_fb, 0, sizeof(s_fb));
    ESP_LOGI(TAG, "SSD1306 initialized at 0x%02x", BOARD_OLED_I2C_ADDR);
    return ESP_OK;
}

static void clear_unlocked(void) {
    memset(s_fb, 0, sizeof(s_fb));
}

void oled_clear(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    xSemaphoreGive(s_lock);
}

static void set_pixel(int x, int y, bool on) {
    if (x < 0 || x >= 128 || y < 0 || y >= 64) {
        return;
    }
    const int index = (y / 8) * 128 + x;
    const uint8_t mask = (uint8_t)(1u << (y % 8));
    if (on) {
        s_fb[index] |= mask;
    } else {
        s_fb[index] &= (uint8_t)~mask;
    }
}

void oled_boot_screen(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    fill_rect(39, 10, 18, 24, true);
    fill_rect(71, 10, 18, 24, true);
    draw_text_centered("VOICE MUSIC", 46);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void flush_unlocked(void) {
    for (int page = 0; page < 8; page++) {
        ESP_ERROR_CHECK_WITHOUT_ABORT(write_cmd((uint8_t)(0xB0 | page)));
        ESP_ERROR_CHECK_WITHOUT_ABORT(write_cmd(0x00));
        ESP_ERROR_CHECK_WITHOUT_ABORT(write_cmd(0x10));
        esp_err_t err = write_data(&s_fb[page * 128], 128);
        if (err != ESP_OK) {
            ESP_LOGW(TAG, "flush failed: %s", esp_err_to_name(err));
            return;
        }
    }
}

void oled_flush(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_display_off(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    write_cmd(0xAE);
    xSemaphoreGive(s_lock);
}

void oled_display_on(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    write_cmd(0xAF);
    xSemaphoreGive(s_lock);
}

static void draw_char(int x, int y, unsigned char c) {
    if (c < 0x20 || c > 0x7e) {
        c = '?';
    }
    const unsigned char *glyph = &font5x7[(unsigned)c * 5];
    for (int col = 0; col < 5; col++) {
        for (int row = 0; row < 8; row++) {
            if (glyph[col] & (1u << row)) {
                set_pixel(x + col, y + row, true);
            }
        }
    }
}

static void draw_text_n(int x, int y, const char *text, int count) {
    for (int i = 0; i < count && text[i] != '\0'; i++) {
        draw_char(x + i * 6, y, (unsigned char)text[i]);
    }
}

static void draw_text_centered(const char *text, int y) {
    const int len = (int)strlen(text);
    draw_text_n((128 - len * 6) / 2, y, text, len);
}

static void draw_text_wrapped_centered(const char *text, int y, int max_lines) {
    char line[22];
    const char *p = text;
    for (int line_no = 0; line_no < max_lines && *p != '\0'; line_no++) {
        while (*p == ' ' || *p == '\n') {
            p++;
        }
        if (*p == '\0') {
            break;
        }
        int used = 0;
        while (*p != '\0' && *p != '\n') {
            while (*p == ' ') {
                p++;
            }
            if (*p == '\0' || *p == '\n') {
                break;
            }
            const char *word = p;
            while (*p != '\0' && *p != ' ' && *p != '\n') {
                p++;
            }
            const int word_len = (int)(p - word);
            const int extra = used == 0 ? 0 : 1;
            if (used + extra + word_len > 21) {
                break;
            }
            if (extra) {
                line[used++] = ' ';
            }
            memcpy(line + used, word, (size_t)word_len);
            used += word_len;
        }
        line[used] = '\0';
        draw_text_centered(line, y);
        y += 10;
    }
}

static void fill_rect(int x, int y, int w, int h, bool on) {
    for (int yy = y; yy < y + h; yy++) {
        for (int xx = x; xx < x + w; xx++) {
            set_pixel(xx, yy, on);
        }
    }
}

static void draw_line(int x0, int y0, int x1, int y1, bool on) {
    int dx = abs(x1 - x0);
    int sx = x0 < x1 ? 1 : -1;
    int dy = -abs(y1 - y0);
    int sy = y0 < y1 ? 1 : -1;
    int err = dx + dy;
    while (true) {
        set_pixel(x0, y0, on);
        if (x0 == x1 && y0 == y1) {
            break;
        }
        int e2 = 2 * err;
        if (e2 >= dy) {
            err += dy;
            x0 += sx;
        }
        if (e2 <= dx) {
            err += dx;
            y0 += sy;
        }
    }
}

static void draw_rect(int x, int y, int w, int h, bool on) {
    draw_line(x, y, x + w - 1, y, on);
    draw_line(x, y + h - 1, x + w - 1, y + h - 1, on);
    draw_line(x, y, x, y + h - 1, on);
    draw_line(x + w - 1, y, x + w - 1, y + h - 1, on);
}

static void draw_char_scaled(int x, int y, unsigned char c, int scale) {
    if (c < 0x20 || c > 0x7e) {
        c = '?';
    }
    const unsigned char *glyph = &font5x7[(unsigned)c * 5];
    for (int col = 0; col < 5; col++) {
        for (int row = 0; row < 8; row++) {
            if (glyph[col] & (1u << row)) {
                fill_rect(x + col * scale, y + row * scale, scale, scale, true);
            }
        }
    }
}

static void draw_text_scaled_centered(const char *text, int y, int scale) {
    const int len = (int)strlen(text);
    if (len == 0) {
        return;
    }
    const int width = len * 6 * scale - scale;
    const int x = (128 - width) / 2;
    for (int i = 0; i < len; i++) {
        draw_char_scaled(x + i * 6 * scale, y, (unsigned char)text[i], scale);
    }
}

static void draw_scrolling_text(const char *text, int y, uint32_t tick_ms) {
    const int len = (int)strlen(text);
    const int width = len * 6;
    if (width <= 126) {
        draw_text_n(0, y, text, 21);
        return;
    }

    // Scroll one copy off-screen while the next copy slides in behind a short
    // fixed gap. Wrapping at exactly width + gap makes the reset invisible.
    const int gap_px = 18;
    const uint32_t speed_ms_per_px = 40;
    const int period = width + gap_px;
    const int offset = (int)((tick_ms / speed_ms_per_px) % (uint32_t)period);
    draw_text_n(-offset, y, text, len);
    draw_text_n(period - offset, y, text, len);
}

static void draw_play_pause_icon(int x, int y, bool playing) {
    if (playing) {
        // Two bars: the track is currently playing.
        fill_rect(x, y, 3, 9, true);
        fill_rect(x + 6, y, 3, 9, true);
    } else {
        // Triangle: the track is paused.
        for (int row = 0; row < 9; row++) {
            const int width = row < 5 ? row : 8 - row;
            fill_rect(x + 2, y + row, width + 1, 1, true);
        }
    }
}

static void draw_eye_height(int cx, int cy, int half_h) {
    if (half_h <= 1) {
        fill_rect(cx - 14, cy - 1, 28, 3, true);
        return;
    }
    fill_rect(cx - 14, cy - half_h, 28, half_h * 2, true);
    if (half_h >= 4) {
        for (int i = 0; i < 2; i++) {
            for (int j = 0; j < 2; j++) {
                set_pixel(cx - 14 + i, cy - half_h + j, false);
                set_pixel(cx + 13 - i, cy - half_h + j, false);
                set_pixel(cx - 14 + i, cy + half_h - 1 - j, false);
                set_pixel(cx + 13 - i, cy + half_h - 1 - j, false);
            }
        }
    }
}

static void draw_buddy_eye(int cx, int cy, bool blink) {
    draw_eye_height(cx, cy, blink ? 1 : 11);
}

static void draw_dots(uint32_t tick_ms) {
    const int active = (int)((tick_ms / 260) % 3);
    static const int centers[3] = {54, 64, 74};
    for (int i = 0; i < 3; i++) {
        const int size = i == active ? 8 : 5;
        fill_rect(centers[i] - size / 2, 28 - size / 2, size, size, true);
    }
}

static void draw_waveform(uint8_t level) {
    // Center-weighted shape; the whole envelope follows the mic level.
    static const uint8_t shape[16] = {
        3, 5, 8, 11, 14, 17, 20, 22, 22, 20, 17, 14, 11, 8, 5, 3,
    };
    for (int i = 0; i < 16; i++) {
        const int h = 2 + (int)level * shape[i] / 100;
        fill_rect(1 + i * 8, 30 - h, 6, h, true);
    }
}

static void draw_offline_icon(void) {
    // Broken-link glyph: two pads and a slash.
    fill_rect(42, 20, 16, 5, true);
    fill_rect(70, 20, 16, 5, true);
    draw_line(50, 10, 78, 34, true);
}

static void draw_voice_icon(bool enabled) {
    fill_rect(49, 17, 8, 12, true);
    draw_line(57, 23, 67, 14, true);
    draw_line(67, 14, 67, 32, true);
    draw_line(67, 32, 57, 23, true);
    if (enabled) {
        draw_line(72, 18, 77, 23, true);
        draw_line(77, 23, 72, 28, true);
    } else {
        draw_line(72, 17, 79, 30, true);
        draw_line(79, 17, 72, 30, true);
    }
}

void oled_show_notice(oled_notice_t kind, const char *text, uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const char *message = text != NULL && text[0] != '\0' ? text : " ";
    switch (kind) {
    case OLED_NOTICE_INFO:
        draw_text_wrapped_centered(message, 22, 3);
        break;
    case OLED_NOTICE_CONNECTING:
        draw_dots(tick_ms);
        draw_text_centered(message, 42);
        break;
    case OLED_NOTICE_OFFLINE:
        draw_offline_icon();
        draw_text_wrapped_centered(message, 40, 2);
        break;
    case OLED_NOTICE_ERROR:
        draw_text_scaled_centered("!", 5, 3);
        draw_text_wrapped_centered(message, 30, 3);
        break;
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_prompt(const char *text) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    draw_text_scaled_centered("?", 3, 2);
    draw_text_wrapped_centered(text != NULL ? text : "", 28, 3);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_listening(uint8_t level) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    draw_waveform(level);
    draw_text_centered("Listening", 43);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_thinking(uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    draw_dots(tick_ms);
    draw_text_centered("Thinking", 43);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_voice(bool enabled) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    draw_voice_icon(enabled);
    draw_text_centered(enabled ? "Voice on" : "Voice off", 43);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_sleep(uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const uint32_t phase = tick_ms % 1400;
    int half_h = 11 - (int)(phase * 10 / 1200);
    if (half_h < 1) {
        half_h = 1;
    }
    draw_eye_height(43, 36, half_h);
    draw_eye_height(85, 36, half_h);
    if (phase > 250) {
        const int lift = (int)((phase / 250) % 4) * 3;
        draw_char_scaled(96, 10 - lift, 'z', 2);
        draw_char_scaled(105, 18 - lift / 2, 'z', 1);
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_wake(uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const uint32_t phase = tick_ms % 1000;
    int half_h = 1 + (int)(phase * 10 / 900);
    if (half_h > 11) {
        half_h = 11;
    }
    draw_eye_height(43, 36, half_h);
    draw_eye_height(85, 36, half_h);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_media(const oled_media_t *media, uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const char *title = media->title[0] != '\0' ? media->title : "No track";
    const char *artist = media->artist[0] != '\0' ? media->artist : " ";
    draw_scrolling_text(title, 14, tick_ms);
    draw_scrolling_text(artist, 28, tick_ms + 350);
    draw_play_pause_icon(2, 42, media->playing);
    draw_rect(14, 46, 114, 4, true);
    if (media->duration_ms > 0) {
        uint32_t filled = (uint32_t)((uint64_t)media->position_ms * 112 /
                                     media->duration_ms);
        if (filled > 112) {
            filled = 112;
        }
        if (filled > 0) {
            fill_rect(15, 47, (int)filled, 2, true);
        }
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_idle(const char *clock, uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();

    // Tiny clock on top, eyes below.
    draw_text_scaled_centered(
        clock != NULL && clock[0] != '\0' ? clock : "--:--", 0, 1);

    static const int8_t look_x[6] = {0, -3, -3, 0, 3, 3};
    static const int8_t look_y[6] = {0, 0, -2, 0, 0, 2};
    const int step = (int)((tick_ms / 1100) % 6);
    const bool blink = (tick_ms % 5200) < 160;
    draw_buddy_eye(43 + look_x[step], 36 + look_y[step], blink);
    draw_buddy_eye(85 + look_x[step], 36 + look_y[step], blink);

    flush_unlocked();
    xSemaphoreGive(s_lock);
}
