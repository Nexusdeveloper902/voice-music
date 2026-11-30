idf_component_register(
    SRCS
        "app_main.c"
        "audio.c"
        "buttons.c"
        "font5x7.c"
        "oled.c"
        "soak.c"
        "voice_session.c"
        "wifi.c"
        "ws_client.c"
        "wakeword/wakeword.cpp"
        "wakeword/micro_features_generator.cc"
    INCLUDE_DIRS "." "wakeword"
    REQUIRES
        driver
        esp_event
        esp_netif
        esp_timer
        esp-tflite-micro
        esp_websocket_client
        esp_wifi
        json
        mbedtls
        nvs_flash
    EMBED_FILES "models/wake_model.tflite"
)
