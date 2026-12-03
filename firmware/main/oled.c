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

static void draw_glyph(int x, int y, const uint8_t glyph[8]) {
    for (int row = 0; row < 8; row++) {
        for (int col = 0; col < 8; col++) {
            if (glyph[row] & (0x80u >> col)) {
                set_pixel(x + col, y + row, true);
            }
        }
    }
}

void oled_boot_screen(void) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    for (int x = 0; x < 128; x++) {
        set_pixel(x, 0, true);
        set_pixel(x, 63, true);
    }
    for (int y = 0; y < 64; y++) {
        set_pixel(0, y, true);
        set_pixel(127, y, true);
    }

    static const uint8_t glyph_v[8] = {0x81, 0x81, 0x42, 0x42,
                                       0x24, 0x24, 0x18, 0x18};
    static const uint8_t glyph_m[8] = {0x81, 0xC3, 0xA5, 0x99,
                                       0x81, 0x81, 0x81, 0x81};
    draw_glyph(52, 28, glyph_v);
    draw_glyph(68, 28, glyph_m);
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

    // Hold the beginning, scroll left until the end has been visible, then
    // leave a small gap before looping.
    const uint32_t hold_ms = 1200;
    const uint32_t speed_ms_per_px = 40;
    const uint32_t gap_ms = 800;
    const uint32_t scroll_ms = (uint32_t)width * speed_ms_per_px;
    const uint32_t cycle_ms = hold_ms + scroll_ms + gap_ms;
    const uint32_t phase = tick_ms % cycle_ms;
    int x = 0;
    if (phase >= hold_ms) {
        x = -(int)((phase - hold_ms) / speed_ms_per_px);
    }
    draw_text_n(x, y, text, len);
}

static void draw_buddy_eye(int cx, int cy, bool blink) {
    if (blink) {
        fill_rect(cx - 14, cy - 2, 28, 4, true);
        return;
    }
    // A soft-cornered square LED eye. No sclera, pupil, brow, or mouth.
    fill_rect(cx - 14, cy - 11, 28, 22, true);
    for (int i = 0; i < 2; i++) {
        for (int j = 0; j < 2; j++) {
            set_pixel(cx - 14 + i, cy - 11 + j, false);
            set_pixel(cx + 13 - i, cy - 11 + j, false);
            set_pixel(cx - 14 + i, cy + 10 - j, false);
            set_pixel(cx + 13 - i, cy + 10 - j, false);
        }
    }
}

void oled_show_media(const oled_media_t *media, uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const char *title = media->title[0] != '\0' ? media->title : "No track";
    const char *artist = media->artist[0] != '\0' ? media->artist : " ";
    draw_scrolling_text(title, 14, tick_ms);
    draw_text_n(0, 28, artist, 21);
    draw_rect(0, 46, 128, 4, true);
    if (media->duration_ms > 0) {
        uint32_t filled = (uint32_t)((uint64_t)media->position_ms * 126 /
                                     media->duration_ms);
        if (filled > 126) {
            filled = 126;
        }
        if (filled > 0) {
            fill_rect(1, 47, (int)filled, 2, true);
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

    char time_part[9] = "--:--";
    char suffix[4] = "";
    if (clock != NULL && clock[0] != '\0') {
        const char *space = strchr(clock, ' ');
        const size_t time_len =
            space != NULL ? (size_t)(space - clock) : strlen(clock);
        if (time_len > 0 && time_len < sizeof(time_part)) {
            memcpy(time_part, clock, time_len);
            time_part[time_len] = '\0';
        }
        if (space != NULL && space[1] != '\0') {
            snprintf(suffix, sizeof(suffix), "%s", space + 1);
        }
    }

    const bool blink = (tick_ms % 5200) < 160;
    draw_buddy_eye(43, 15, blink);
    draw_buddy_eye(85, 15, blink);
    draw_text_scaled_centered(time_part, 31, 3);
    if (suffix[0] != '\0') {
        draw_text_scaled_centered(suffix, 55, 1);
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_status(const char *title, const char *body) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    if (title != NULL) {
        draw_text_n(0, 0, title, 21);
        for (int x = 0; x < 128; x++) {
            set_pixel(x, 9, true);
        }
    }
    int y = 14;
    const char *p = body != NULL ? body : "";
    for (int line = 0; line < 4 && *p != '\0'; line++) {
        while (*p == ' ' || *p == '\n') {
            p++;
        }
        const char *start = p;
        int n = 0;
        while (*p != '\0' && *p != '\n' && n < 20) {
            p++;
            n++;
        }
        draw_text_n(0, y, start, n);
        y += 10;
    }
    flush_unlocked();
    xSemaphoreGive(s_lock);
}
