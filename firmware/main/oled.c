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

static void draw_text_centered(const char *text, int y) {
    const int len = (int)strlen(text);
    draw_text_n((128 - len * 6) / 2, y, text, len);
}

static void draw_text_right(const char *text, int y) {
    const int len = (int)strlen(text);
    draw_text_n(128 - len * 6, y, text, len);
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

static void fill_ellipse(int cx, int cy, int rx, int ry, bool on) {
    const int rx2 = rx * rx;
    const int ry2 = ry * ry;
    const int limit = rx2 * ry2;
    for (int y = -ry; y <= ry; y++) {
        for (int x = -rx; x <= rx; x++) {
            if (x * x * ry2 + y * y * rx2 <= limit) {
                set_pixel(cx + x, cy + y, on);
            }
        }
    }
}

static void draw_play_pause(int x, int y, bool playing) {
    if (playing) {
        fill_rect(x, y, 3, 9, true);
        fill_rect(x + 6, y, 3, 9, true);
    } else {
        for (int row = 0; row < 9; row++) {
            int width = row < 5 ? row : 8 - row;
            fill_rect(x + 2, y + row, width + 1, 1, true);
        }
    }
}

static void draw_equalizer(uint32_t tick_ms, bool playing) {
    static const uint8_t levels[16] = {
        2, 5, 9, 4, 7, 11, 3, 6, 10, 4, 8, 5, 12, 3, 7, 9,
    };
    for (int i = 0; i < 16; i++) {
        const int h = playing ? 3 + levels[(i + tick_ms / 90) % 16] : 2;
        fill_rect(i * 8, 42 - h, 6, h, true);
    }
}

static void draw_eye(int cx, int cy, int look, bool blink) {
    if (blink) {
        fill_rect(cx - 14, cy - 1, 28, 3, true);
        return;
    }
    fill_ellipse(cx, cy, 15, 12, true);
    fill_ellipse(cx + look, cy, 4, 4, false);
    // A tiny catchlight makes the eyes read as eyes rather than holes.
    set_pixel(cx + look - 2, cy - 2, true);
    draw_line(cx - 13, cy - 17, cx + 13, cy - 18, true);
}

static void format_time(uint32_t ms, char out[12]) {
    const uint32_t seconds = ms / 1000;
    snprintf(out, 12, "%lu:%02lu", (unsigned long)(seconds / 60),
             (unsigned long)(seconds % 60));
}

void oled_show_media(const oled_media_t *media, uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const char *title = media->title[0] != '\0' ? media->title : "No track";
    const char *artist = media->artist[0] != '\0' ? media->artist : " ";
    draw_text_n(0, 0, title, 19);
    draw_play_pause(118, 1, media->playing);
    draw_text_n(0, 9, artist, 21);
    if (media->album[0] != '\0') {
        draw_text_n(0, 18, media->album, 21);
    }
    draw_equalizer(tick_ms, media->playing);

    draw_rect(0, 45, 128, 5, true);
    if (media->duration_ms > 0) {
        uint32_t filled = (uint32_t)((uint64_t)media->position_ms * 126 /
                                     media->duration_ms);
        if (filled > 126) {
            filled = 126;
        }
        if (filled > 0) {
            fill_rect(1, 46, (int)filled, 3, true);
        }
    }

    char elapsed[12];
    char total[12];
    format_time(media->position_ms, elapsed);
    format_time(media->duration_ms, total);
    draw_text_n(0, 53, elapsed, 6);
    draw_text_right(total, 53);
    flush_unlocked();
    xSemaphoreGive(s_lock);
}

void oled_show_idle(uint32_t tick_ms) {
    if (s_lock == NULL || xSemaphoreTake(s_lock, pdMS_TO_TICKS(1000)) != pdTRUE) {
        return;
    }
    clear_unlocked();
    const bool blink = (tick_ms % 5200) < 150;
    const int look = (((tick_ms / 1700) % 3) - 1) * 4;
    draw_eye(39, 27, look, blink);
    draw_eye(89, 27, look, blink);
    draw_line(55, 48, 64, 51, true);
    draw_line(64, 51, 73, 48, true);
    draw_text_centered("READY", 56);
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
