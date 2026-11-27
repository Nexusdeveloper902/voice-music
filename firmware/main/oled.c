#include "oled.h"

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
