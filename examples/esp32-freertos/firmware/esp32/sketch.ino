// FreeRTOS on the ESP32 (Arduino C++): a button interrupt gives a semaphore, a high-priority
// task takes it and queues the press time; a sampler task queues a counter every 200 ms; a
// logger task prints the queue under a mutex, and a blink task toggles the LED at 4 Hz.

const int BUTTON = 4, LED = 13;

QueueHandle_t events;          // int: > 0 sample number, < 0 −(press time in ms)
SemaphoreHandle_t pressed;     // given by the ISR
SemaphoreHandle_t serialLock;  // one task prints at a time

void onPress() { xSemaphoreGiveFromISR(pressed, nullptr); }

void buttonTask(void*) {
  for (;;) {
    xSemaphoreTake(pressed, portMAX_DELAY);
    int e = -(int)xTaskGetTickCount();
    xQueueSend(events, &e, portMAX_DELAY);
  }
}

void samplerTask(void*) {
  TickType_t last = xTaskGetTickCount();
  for (int n = 1;; n++) {
    vTaskDelayUntil(&last, pdMS_TO_TICKS(200));
    xQueueSend(events, &n, portMAX_DELAY);
  }
}

void loggerTask(void*) {
  int e;
  for (;;) {
    xQueueReceive(events, &e, portMAX_DELAY);
    xSemaphoreTake(serialLock, portMAX_DELAY);
    if (e < 0) {
      Serial.print("press at ");
      Serial.println(-e);
    } else {
      Serial.print("sample ");
      Serial.println(e);
    }
    xSemaphoreGive(serialLock);
  }
}

void setup() {
  Serial.begin(115200);
  pinMode(LED, OUTPUT);
  pinMode(BUTTON, INPUT_PULLUP);
  events = xQueueCreate(8, sizeof(int));
  pressed = xSemaphoreCreateBinary();
  serialLock = xSemaphoreCreateMutex();
  xTaskCreatePinnedToCore(loggerTask, "logger", 4096, nullptr, 1, nullptr, 1);
  xTaskCreatePinnedToCore(samplerTask, "sampler", 2048, nullptr, 2, nullptr, 1);
  xTaskCreatePinnedToCore(buttonTask, "button", 2048, nullptr, 3, nullptr, 1);
  attachInterrupt(digitalPinToInterrupt(BUTTON), onPress, FALLING);
}

// loop() is the Arduino loopTask (priority 1): the blinker.
void loop() {
  digitalWrite(LED, !digitalRead(LED));
  delay(125);
}
