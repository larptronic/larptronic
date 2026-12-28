//! M0 acceptance: example projects run headless with the expected behavior and diagnostics.

use std::path::{Path, PathBuf};
use std::process::Command;

fn run(example: &str, dur: &str) -> serde_json::Value {
    run_dir(&examples().join(example), dur)
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn run_dir(dir: &Path, dur: &str) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", dur, "--json"])
        .output()
        .expect("lt runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json report")
}

/// A copy of `example` (project, firmware, stimuli) in a temp dir, changed by `edit`.
fn variant(example: &str, tag: &str, edit: impl FnOnce(&Path)) -> PathBuf {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
            if e.file_name() == ".build" {
                continue;
            }
            let dest = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &dest);
            } else {
                std::fs::copy(e.path(), dest).unwrap();
            }
        }
    }
    let dir = std::env::temp_dir().join(format!("lt-{example}-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&examples().join(example), &dir);
    edit(&dir);
    dir
}

fn edit_file(path: &Path, from: &str, to: &str) {
    let s = std::fs::read_to_string(path).unwrap();
    assert!(s.contains(from), "{from} not in {}", path.display());
    std::fs::write(path, s.replace(from, to)).unwrap();
}

fn codes(r: &serde_json::Value) -> Vec<String> {
    r["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn blink() {
    let r = run("blink", "2.1s");
    assert_eq!(r["serial"]["uno"], "blink start\r\nt=1000\r\nt=2000\r\n");
    assert!(codes(&r).is_empty());
}

#[test]
fn button_drives_led() {
    let r = run("button", "2s");
    assert_eq!(r["serial"]["uno"], "released\r\npressed\r\nreleased\r\n");
    assert_eq!(r["leds_ma"]["led1"], 0.0);
    let pressed = run("button", "1s");
    let ma = pressed["leds_ma"]["led1"].as_f64().unwrap();
    assert!((10.0..15.0).contains(&ma), "{ma} mA through 220 Ω");
    assert!(codes(&pressed).is_empty());
}

#[test]
fn esp32_runs_micropython() {
    let r = run("esp32-micropython", "2s");
    assert_eq!(
        r["serial"]["esp32"],
        "esp32 ready\nreleased\npressed\nreleased\n"
    );
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let pressed = run("esp32-micropython", "1s");
    let ma = pressed["leds_ma"]["led1"].as_f64().unwrap();
    assert!((4.0..7.0).contains(&ma), "{ma} mA from 3.3 V through 220 Ω");
}

#[test]
fn esp32_micropython_drives_the_i2c_bus() {
    let r = run("esp32-i2c", "1.6s");
    assert_eq!(
        r["serial"]["esp32"],
        "found ['0x3c', '0x48']\ntemp 21.0\ntemp 21.0\ntemp 40.0\ntemp 40.0\n"
    );
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    // 40 °C → an 80-column bar on page 3 (rows 24–31), nothing else lit.
    let rows = r["displays"]["oled"]["rows"].as_array().unwrap();
    let bar = format!("{}{}", "f".repeat(20), "0".repeat(12));
    for (y, row) in rows.iter().enumerate() {
        let want = if (24..32).contains(&y) {
            bar.clone()
        } else {
            "0".repeat(32)
        };
        assert_eq!(row.as_str().unwrap(), want, "row {y}");
    }
}

#[test]
fn analog_read_follows_pot() {
    let r = run("analog", "1s");
    let serial = r["serial"]["uno"].as_str().unwrap();
    assert!(serial.starts_with("256 1.25\r\n"), "{serial}");
    assert!(serial.contains("818 4.00\r\n"), "{serial}");
}

#[test]
fn night_light_switches_led_through_transistor() {
    let r = run("night-light", "2s");
    assert_eq!(r["serial"]["uno"], "night: light on\r\nday: light off\r\n");
    assert_eq!(r["leds_ma"]["led1"], 0.0);
    let night = run("night-light", "1s");
    let ma = night["leds_ma"]["led1"].as_f64().unwrap();
    assert!(
        (15.0..19.0).contains(&ma),
        "{ma} mA: (5 V − Vf 3.1 V − Vce,sat) / 100 Ω"
    );
    assert!(codes(&night).is_empty(), "{:?}", codes(&night));
}

#[test]
fn battery_life_from_a_switched_led() {
    // On for 1 s of 2: average half of (3 V − ~1.96 V) / 105.3 Ω ≈ 4.9 mA → 2500 mAh lasts ~510 h.
    let r = run("battery-led", "2s");
    let bat = r["supplies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "bat")
        .unwrap();
    let (avg, life) = (
        bat["avg_ma"].as_f64().unwrap(),
        bat["life_h"].as_f64().unwrap(),
    );
    assert!(
        (4.5..5.3).contains(&avg) && (470.0..560.0).contains(&life),
        "{bat}"
    );
    assert_eq!(bat["i_ma"], 0.0, "switched off at the end");
    let on = run("battery-led", "500ms");
    let vled = on["probes"]["vled"].as_f64().unwrap();
    assert!((1.9..2.05).contains(&vled), "LED forward voltage {vled}");
    assert!(codes(&on).is_empty(), "{:?}", codes(&on));
}

#[test]
fn mistakes_are_diagnosed() {
    let c = codes(&run("led-no-resistor", "500ms"));
    for code in ["LED_OVERCURRENT", "PIN_OVERCURRENT", "FLOATING_INPUT"] {
        assert!(c.iter().any(|x| x == code), "missing {code} in {c:?}");
    }
}

#[test]
fn runs_are_deterministic() {
    let a = run("button", "2s");
    let b = run("button", "2s");
    assert_eq!(a["trace_hash"], b["trace_hash"]);
    assert_eq!(a["events"], b["events"]);
}

#[test]
fn uno_and_esp32_talk_over_uart() {
    let r = run("uno-esp32-uart", "2s");
    let esp = r["serial"]["esp32"].as_str().unwrap();
    assert!(
        esp.starts_with("esp32 ready, threshold 512\npot 256 led off\n"),
        "{esp}"
    );
    // Pot turned up at 1 s; threshold typed into the ESP32's monitor at 1.5 s.
    assert!(esp.contains("pot 818 led on\n"), "{esp}");
    assert!(
        esp.ends_with("threshold 900\npot 818 led off\npot 818 led off\n"),
        "{esp}"
    );
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(r["leds_ma"]["uno.L"], 0.0);
    let lit = run("uno-esp32-uart", "1400ms")["leds_ma"]["uno.L"]
        .as_f64()
        .unwrap();
    assert!(lit > 1.0, "ESP32 reply turns the Uno LED on: {lit} mA");
}

#[test]
fn uart_mistakes_are_diagnosed() {
    // 5 V TX straight into the 3.3 V ESP32: data still arrives, the pin is overstressed.
    let direct = variant("uno-esp32-uart", "direct", |d| {
        edit_file(
            &d.join("project.json"),
            r#""a": "r1.2", "b": "esp32.RX2""#,
            r#""a": "uno.D1", "b": "esp32.RX2""#,
        );
    });
    let r = run_dir(&direct, "1200ms");
    assert!(
        codes(&r).contains(&"PIN_OVERVOLTAGE".to_string()),
        "{:?}",
        codes(&r)
    );
    assert!(r["serial"]["esp32"].as_str().unwrap().contains("pot 256"));

    let baud = variant("uno-esp32-uart", "baud", |d| {
        edit_file(
            &d.join("firmware/esp32/main.py"),
            "UART(2, baudrate=9600)",
            "UART(2, baudrate=115200)",
        );
    });
    let r = run_dir(&baud, "1200ms");
    assert_eq!(codes(&r), ["UART_BAUD_MISMATCH"]);
    assert!(!r["serial"]["esp32"].as_str().unwrap().contains("pot"));

    let tx_tx = variant("uno-esp32-uart", "txtx", |d| {
        edit_file(
            &d.join("project.json"),
            r#""a": "esp32.TX2", "b": "uno.D0""#,
            r#""a": "esp32.TX2", "b": "uno.D1""#,
        );
    });
    let c = codes(&run_dir(&tx_tx, "1200ms"));
    assert!(c.contains(&"UART_TX_TO_TX".to_string()), "{c:?}");
    // 100 bytes typed while the script sleeps: only the 64-byte buffer survives.
    let flood = variant("uno-esp32-uart", "flood", |d| {
        edit_file(
            &d.join("firmware/esp32/main.py"),
            "time.sleep_ms(5)",
            "time.sleep_ms(500)",
        );
        let text = "1".repeat(100);
        edit_file(
            &d.join("stimuli/default.json"),
            "[",
            &format!(
                r#"[{{ "t_ms": 100, "part": "esp32", "action": "serial", "text": "{text}\n" }},"#
            ),
        );
    });
    let c = codes(&run_dir(&flood, "1200ms"));
    assert!(c.contains(&"UART_RX_OVERFLOW".to_string()), "{c:?}");
    for d in [direct, baud, tx_tx, flood] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn two_esp32_exchange_espnow() {
    let r = run("espnow-remote", "2s");
    let (remote, light) = (
        r["radios"]["remote"].as_str().unwrap(),
        r["radios"]["light"].as_str().unwrap(),
    );
    assert_eq!(
        r["serial"]["remote"],
        format!(
            "remote {remote}\nsent on\nreply b'ack on' from {light}\nsent off\nreply b'ack off' from {light}\n"
        )
    );
    assert_eq!(
        r["serial"]["light"],
        format!("light {light}\ngot b'on' from {remote} acked\ngot b'off' from {remote} acked\n")
    );
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(r["leds_ma"]["led1"], 0.0);
    let on = run("espnow-remote", "1s")["leds_ma"]["led1"]
        .as_f64()
        .unwrap();
    assert!(on > 3.0, "button held at 1 s: LED on ({on} mA)");
}

#[test]
fn espnow_mistakes_are_diagnosed() {
    // Unicast to a MAC no board has: nothing arrives, send() reports no ACK.
    let wrong = variant("espnow-remote", "mac", |d| {
        edit_file(
            &d.join("firmware/remote/main.py"),
            r"BROADCAST = b'\xff' * 6",
            r"BROADCAST = b'\x24\x0a\xc4\x00\x00\x01'",
        );
    });
    let r = run_dir(&wrong, "1s");
    assert_eq!(codes(&r), ["ESPNOW_NOT_DELIVERED"]);
    assert!(!r["serial"]["light"].as_str().unwrap().contains("got"));

    // 20 frames of 50 bytes while the light sleeps: 9 fit the 526-byte buffer.
    let flood = variant("espnow-remote", "flood", |d| {
        edit_file(
            &d.join("firmware/remote/main.py"),
            "was = False\n",
            "for i in range(20):\n    e.send(BROADCAST, b'x' * 50)\nwas = False\n",
        );
        edit_file(
            &d.join("firmware/light/main.py"),
            "while True:\n",
            "import time\ntime.sleep_ms(500)\nn = 0\nwhile e.any():\n    e.recv(0)\n    n += 1\nprint('frames', n)\nwhile True:\n",
        );
    });
    let r = run_dir(&flood, "1s");
    assert!(
        r["serial"]["light"]
            .as_str()
            .unwrap()
            .contains("frames 9\n"),
        "{}",
        r["serial"]["light"]
    );
    assert!(
        codes(&r).contains(&"ESPNOW_RX_OVERFLOW".to_string()),
        "{:?}",
        codes(&r)
    );
    for d in [wrong, flood] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn user_component_runs_its_rhai_behavior() {
    let r = run("user-component", "2100ms");
    assert_eq!(r["serial"]["blink"], "enabled\n");
    // Enabled at 500 ms, OUT toggles every 250 ms: rising edges at 750, 1250, 1750 ms.
    assert_eq!(r["serial"]["uno"], "1\r\n3\r\n");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let lit = run("user-component", "1300ms")["leds_ma"]["led1"]
        .as_f64()
        .unwrap();
    assert!(
        (10.0..14.0).contains(&lit),
        "OUT high drives the LED: {lit} mA"
    );
}

#[test]
fn broken_user_components_fault_gracefully() {
    let project = |d: &Path| d.join("project.json");
    // Budget overrun in a hook: the component stops, the Uno keeps running.
    let spin = variant("user-component", "spin", |d| {
        edit_file(
            &project(d),
            r#"fn on_timer() {\n"#,
            r#"fn on_timer() {\n    loop {}\n"#,
        );
    });
    let r = run_dir(&spin, "2100ms");
    // A faulted component releases its pins, so the Uno's D2 is left floating.
    assert_eq!(codes(&r), ["SCRIPT_FAULT", "FLOATING_INPUT"]);
    let msg = r["diagnostics"][0]["message"].as_str().unwrap();
    assert!(msg.contains("budget"), "{msg}");
    assert_eq!(
        r["serial"]["uno"], "0\r\n0\r\n",
        "no edges after the fault, sketch alive"
    );

    // Runtime error (unknown pin) and a syntax error both fault instead of failing the run.
    let typo = variant("user-component", "typo", |d| {
        edit_file(
            &project(d),
            r#"drive(\"OUT\", 0.0);\n}"#,
            r#"drive(\"OTU\", 0.0);\n}"#,
        );
    });
    let r = run_dir(&typo, "200ms");
    assert!(
        r["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("unknown pin `OTU`")
    );
    let syntax = variant("user-component", "syntax", |d| {
        edit_file(&project(d), "fn init() {", "fn init( {");
    });
    let r = run_dir(&syntax, "200ms");
    assert_eq!(codes(&r)[0], "SCRIPT_FAULT");
    assert!(
        r["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("does not compile")
    );
    for d in [spin, typo, syntax] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn uno_accurate_runs_avr_firmware_instruction_by_instruction() {
    let r = run("uno-accurate", "1.2s");
    assert_eq!(
        r["serial"]["uno"],
        "accurate mode, ATmega328P @ 16 MHz\n\
         t=0 a0=256 presses=0\nt=250 a0=256 presses=0\nt=500 a0=256 presses=1\n\
         t=750 a0=818 presses=1\necho H\necho I\nt=1000 a0=818 presses=1\n"
    );
    assert!(codes(&r).is_empty(), "{r}");
    // OCR1A = 818 / 4 = 204 of 255 through 220 Ω: the LED averages about 80% of its full current.
    let ma = r["leds_ma"]["led1"].as_f64().unwrap();
    assert!((8.0..11.0).contains(&ma), "{ma}");
}

/// The Arduino core for accurate mode (toolchain/avr) matches the register-level C version of
/// `uno-accurate`: analogRead, analogWrite (timer PWM), attachInterrupt, millis, Serial in and out.
#[test]
fn arduino_sketch_in_accurate_mode_matches_register_level_c() {
    const SKETCH: &str = r#"
volatile byte presses;
void press() { presses++; }
unsigned long next;
void setup() {
  Serial.begin(115200);
  pinMode(2, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(2), press, FALLING);
  Serial.print("accurate mode, ATmega328P @ 16 MHz\n");
}
void loop() {
  if (millis() >= next) {
    int a0 = analogRead(A0);
    analogWrite(9, a0 >> 2);
    Serial.print("t="); Serial.print(next); Serial.print(" a0="); Serial.print(a0);
    Serial.print(" presses="); Serial.print(presses); Serial.print("\n");
    next += 250;
  }
  if (Serial.available()) {
    char c = Serial.read();
    Serial.print("echo "); Serial.print((char)(c >= 'a' && c <= 'z' ? c - 32 : c)); Serial.print("\n");
  }
}
"#;
    let dir = variant("uno-accurate", "arduino", |d| {
        std::fs::remove_file(d.join("firmware/uno/firmware.hex")).unwrap();
        std::fs::write(d.join("firmware/uno/sketch.ino"), SKETCH).unwrap();
        edit_file(
            &d.join("project.json"),
            r#""kind": "uno","#,
            r#""kind": "uno", "params": { "accurate": 1 },"#,
        );
    });
    let (c, arduino) = (run("uno-accurate", "1.2s"), run_dir(&dir, "1.2s"));
    assert_eq!(arduino["serial"], c["serial"]);
    assert!(codes(&arduino).is_empty(), "{arduino}");
    let ma = |r: &serde_json::Value| r["leds_ma"]["led1"].as_f64().unwrap();
    assert!(
        (ma(&arduino) - ma(&c)).abs() < 0.1,
        "{} vs {} mA",
        ma(&arduino),
        ma(&c)
    );
    assert!(
        dir.join(".build/uno.hex").exists(),
        "built for the ATmega328P, not wasm"
    );
}

/// Fast and accurate mode run the same sketch to the same output (millis() quantises to the
/// 1.024 ms timer0 overflow on a real Uno, hence 999).
#[test]
fn uno_and_nano_sketches_give_the_same_output_in_both_modes() {
    for example in [
        "blink",
        "button",
        "analog",
        "night-light",
        "user-component",
        "uno-esp32-uart",
        "nano-mega-uart",
        "i2c-displays",
        "actuators",
        "interrupts",
        "spi-matrix",
        "spi-adc",
        "shift-7seg",
        "relay-pir",
        "i2c-sensors",
        "stepper",
        "dht-lcd",
        "rtc-clock",
        "keypad-buzzer",
        "analog-inputs",
    ] {
        let dir = variant(example, "accurate", |d| {
            let p = d.join("project.json");
            let mut j: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            for part in j["parts"].as_array_mut().unwrap() {
                if part["kind"] == "uno" || part["kind"] == "nano" {
                    part["params"] = serde_json::json!({ "accurate": 1 });
                }
            }
            std::fs::write(&p, j.to_string()).unwrap();
        });
        let (fast, accurate) = (run(example, "2.1s"), run_dir(&dir, "2.1s"));
        let want = fast["serial"].to_string();
        let want = want.replace("t=1000", "t=999").replace("t=2000", "t=1999"); // blink
        assert_eq!(accurate["serial"].to_string(), want, "{example}");
        assert_eq!(accurate["leds_ma"], fast["leds_ma"], "{example}");
        assert_eq!(accurate["displays"], fast["displays"], "{example}");
    }
}

#[test]
fn actuators_follow_the_pot_in_both_modes() {
    let fast = run("actuators", "2.1s");
    assert!(codes(&fast).is_empty(), "{:?}", codes(&fast));
    // Pot at 0.9: 162°, forward at duty 204/255, 1121 Hz.
    assert_eq!(fast["actuators"]["arm"]["angle_deg"], 162.0);
    assert_eq!(fast["actuators"]["bz"]["hz"], 1121.0);
    let rpm = fast["actuators"]["wheel"]["rpm"].as_f64().unwrap();
    assert!((100.0..130.0).contains(&rpm), "{rpm}");
    // Accurate mode: Servo from Timer1 interrupts, tone from Timer2, analogWrite from timer0.
    let dir = variant("actuators", "accurate", |d| {
        let p = d.join("project.json");
        let text = std::fs::read_to_string(&p).unwrap();
        let text = text.replace(
            r#""kind": "uno","#,
            r#""kind": "uno", "params": { "accurate": 1 },"#,
        );
        std::fs::write(&p, text).unwrap();
    });
    let acc = run_dir(&dir, "2.1s");
    assert!(codes(&acc).is_empty(), "{:?}", codes(&acc));
    for (key, field, tol) in [
        ("arm", "angle_deg", 0.5),
        ("bz", "hz", 1.0),
        ("wheel", "rpm", 2.0),
    ] {
        let (a, f) = (
            &acc["actuators"][key][field],
            &fast["actuators"][key][field],
        );
        assert!(
            (a.as_f64().unwrap() - f.as_f64().unwrap()).abs() <= tol,
            "{key}: {a} vs {f}"
        );
    }
}

#[test]
fn interrupts_count_presses_during_delay() {
    let r = run("interrupts", "1.3s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    // Presses at 150, 550 and 700 ms; the loop prints at 400, 800 and 1200 ms.
    assert_eq!(
        r["serial"]["uno"],
        "presses 1\r\npresses 3\r\npresses 3\r\n"
    );
    assert!(
        r["leds_ma"]["led1"].as_f64().unwrap() > 5.0,
        "odd count leaves the LED on"
    );
}

#[test]
fn spi_matrix_shows_the_scrolled_heart() {
    let r = run("spi-matrix", "2.1s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let m = &r["displays"]["matrix"];
    assert_eq!(m["on"], true);
    // Frame 6: each row rotated right by 6.
    assert_eq!(
        m["rows"],
        serde_json::json!(["00", "99", "ff", "ff", "f9", "f0", "60", "00"])
    );
}

#[test]
fn esp32_irq_adc_counts_presses_and_samples_the_adc() {
    let r = run("esp32-irq-adc", "1.6s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["esp32"],
        "presses 1 adc 512\npresses 2 adc 1023\npresses 2 adc 1023\n"
    );
}

/// FreeRTOS on the ESP32 (C++): ISR → semaphore → high-priority task → queue → logger,
/// a periodic sampler (vTaskDelayUntil) and loop() as the low-priority blinker.
#[test]
fn esp32_freertos_tasks_queue_and_semaphores() {
    let r = run("esp32-freertos", "1.05s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["esp32"],
        "sample 1\r\npress at 250\r\nsample 2\r\nsample 3\r\npress at 650\r\nsample 4\r\nsample 5\r\n"
    );
    assert!(
        r["leds_ma"]["led1"].as_f64().unwrap() > 1.0,
        "blinker on at 1 s"
    );
}

/// Equal priorities share the CPU tick by tick; a higher priority preempts both.
#[test]
fn esp32_freertos_round_robin_and_preemption() {
    let dir = variant("esp32-freertos", "rr", |d| {
        std::fs::write(
            d.join("firmware/esp32/sketch.ino"),
            "volatile unsigned long a = 0, b = 0;\n\
             void spinA(void*) { for (;;) a++; }\n\
             void spinB(void*) { for (;;) b++; }\n\
             void high(void*) { for (;;) { vTaskDelay(100); Serial.print(a > 0 && b > 0 ? \"both \" : \"starved \"); Serial.println(xTaskGetTickCount()); } }\n\
             void setup() {\n\
               Serial.begin(115200);\n\
               xTaskCreate(spinA, \"a\", 1024, nullptr, 1, nullptr);\n\
               xTaskCreate(spinB, \"b\", 1024, nullptr, 1, nullptr);\n\
               xTaskCreate(high, \"h\", 2048, nullptr, 5, nullptr);\n\
             }\n\
             void loop() { delay(1000); }\n",
        )
        .unwrap();
        std::fs::write(d.join("stimuli/default.json"), "[]").unwrap();
    });
    let r = run_dir(&dir, "350ms");
    assert_eq!(r["serial"]["esp32"], "both 100\r\nboth 200\r\nboth 300\r\n");
}

#[test]
fn spi_adc_reads_the_pot_and_draws_the_bar() {
    let r = run("spi-adc", "1s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    // Pot at 1/4 of 5 V, then 3/4 from 500 ms: codes 256 and 768.
    assert_eq!(r["serial"]["uno"], "adc 256\r\nadc 256\r\nadc 768\r\n");
    let rows = &r["displays"]["matrix"]["rows"];
    assert_eq!(rows[5], "ff");
    assert_eq!(rows[6], "00");
}

/// Pin.irq and machine.Timer callbacks run as soft IRQs, also inside time.sleep.
#[test]
fn esp32_pin_irq_and_timer_run_their_callbacks() {
    let dir = variant("interrupts", "esp32-irq", |d| {
        std::fs::remove_dir_all(d.join("firmware")).unwrap();
        std::fs::create_dir_all(d.join("firmware/esp32")).unwrap();
        std::fs::write(
            d.join("project.json"),
            r#"{ "format": 1, "name": "esp32-irq",
              "parts": [ { "id": "esp32", "kind": "esp32", "x": 0, "y": 0 },
                         { "id": "btn", "kind": "button", "x": 380, "y": 40 } ],
              "wires": [ { "id": "w1", "a": "esp32.D4", "b": "btn.1" },
                         { "id": "w2", "a": "btn.2", "b": "esp32.GND" } ] }"#,
        )
        .unwrap();
        std::fs::write(
            d.join("firmware/esp32/main.py"),
            "from machine import Pin, Timer
import time
\
             n = [0, 0]
\
             def press(p):
    n[0] += 1
\
             def tick(t):
    n[1] += 1
\
             Pin(4, Pin.IN, Pin.PULL_UP).irq(handler=press, trigger=Pin.IRQ_FALLING)
\
             tim = Timer(0, mode=Timer.PERIODIC, period=250, callback=tick)
\
             for i in range(3):
    time.sleep_ms(400)
    print(n)
\
             tim.deinit()
\
             time.sleep(1)
\
             print(n)
",
        )
        .unwrap();
    });
    // Presses at 150, 550 and 700 ms (stimuli of the interrupts example).
    let r = run_dir(&dir, "2.5s");
    assert_eq!(r["serial"]["esp32"], "[1, 1]\n[3, 3]\n[3, 4]\n[3, 4]\n");
}

/// MicroPython machine.SPI reaches the bus; a MAX7219 on 3.3 V logic never sees CS high
/// (VIH 3.5 V), so it stays blank, as the datasheet implies.
#[test]
fn esp32_spi_writes_and_reads_the_bus() {
    let dir = variant("esp32-servo", "spi", |d| {
        std::fs::write(
            d.join("project.json"),
            r#"{ "format": 1, "name": "esp32-spi",
              "parts": [ { "id": "esp32", "kind": "esp32", "x": 0, "y": 0 },
                         { "id": "matrix", "kind": "core/max7219-matrix-8x8", "x": 400, "y": 0 } ],
              "wires": [ { "id": "w1", "a": "matrix.VCC", "b": "esp32.VIN" },
                         { "id": "w2", "a": "matrix.GND", "b": "esp32.GND" },
                         { "id": "w3", "a": "matrix.DIN", "b": "esp32.D23" },
                         { "id": "w4", "a": "matrix.CS", "b": "esp32.D5" },
                         { "id": "w5", "a": "matrix.CLK", "b": "esp32.D18" } ] }"#,
        )
        .unwrap();
        std::fs::write(
            d.join("firmware/esp32/main.py"),
            "from machine import Pin, SPI\n\
             cs = Pin(5, Pin.OUT, value=1)\n\
             spi = SPI(2, 1_000_000)\n\
             for reg, val in ((0x0c, 1), (0x0f, 1)):\n    \
             cs.off()\n    spi.write(bytes([reg, val]))\n    cs.on()\n\
             print(spi.read(2, 0x5a))\n",
        )
        .unwrap();
        std::fs::write(d.join("stimuli/default.json"), "[]").unwrap();
    });
    let r = run_dir(&dir, "200ms");
    assert_eq!(r["serial"]["esp32"], "b'\\xff\\xff'\n");
    assert_eq!(r["displays"]["matrix"]["on"], false);
}

#[test]
fn esp32_pwm_drives_a_servo() {
    let r = run("esp32-servo", "1.5s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(r["serial"]["esp32"], "angle 89\nangle 180\n");
    assert_eq!(r["actuators"]["arm"]["angle_deg"], 180.0);
}

#[test]
fn i2c_displays_follow_the_sensor() {
    let r = run("i2c-displays", "2.1s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let serial = r["serial"]["uno"].as_str().unwrap();
    assert!(
        serial.starts_with("23.5\r\n") && serial.ends_with("-4.5\r\n"),
        "{serial}"
    );
    let lcd = &r["displays"]["lcd"];
    assert_eq!(
        lcd["rows"],
        serde_json::json!(["Temperature:    ", "-4.5°C          "])
    );
    assert_eq!(lcd["backlight"], true);
    // OLED: the title in the top rows and the frame's top edge at y = 12, x 0–127.
    let oled = r["displays"]["oled"]["rows"].as_array().unwrap();
    assert_eq!(oled[12], "f".repeat(32));
    assert_ne!(oled[0], "0".repeat(32));
}

#[test]
fn nano_and_mega_talk_over_serial1() {
    let r = run("nano-mega-uart", "1500ms");
    let mega = r["serial"]["mega"].as_str().unwrap();
    // The Nano's A7 pot, then the Mega's own A8 pot; the Nano's pot turned up at 1 s.
    assert!(mega.starts_with("nano 256 A8 511\r\n"), "{mega}");
    assert!(mega.ends_with("nano 818 A8 511\r\n"), "{mega}");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    // D44 PWM follows the reading (duty 64/255, then 204/255).
    let dim = run("nano-mega-uart", "900ms")["leds_ma"]["led1"]
        .as_f64()
        .unwrap();
    let bright = r["leds_ma"]["led1"].as_f64().unwrap();
    assert!(dim > 1.0 && bright > 3.0 * dim, "{dim} {bright}");
}

#[test]
fn mega_has_no_accurate_mode() {
    let dir = variant("nano-mega-uart", "megaaccurate", |d| {
        edit_file(
            &d.join("project.json"),
            r#""kind": "mega","#,
            r#""kind": "mega", "params": { "accurate": 1 },"#,
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "10ms"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success()
            && err.contains("mega: accurate mode supports ATmega328P boards only"),
        "{err}"
    );
}

#[test]
fn bad_hex_firmware_is_refused() {
    let dir = variant("uno-accurate", "badhex", |d| {
        edit_file(&d.join("firmware/uno/firmware.hex"), ":10", ":11");
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "10ms"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("uno: HEX line 1"),
        "{err}"
    );
}

/// §4.7 with fast boards: no keyframes, so a rewind replays the input log from t = 0.
#[test]
fn fast_board_rewind_replays_the_input_log() {
    use app_core::{Timeline, sim::Action};
    use sim_core::PS_PER_MS;
    let new = || {
        let (project, fw) = lt_cli::load_project(&examples().join("button")).unwrap();
        Timeline::new(project, fw, vec![]).unwrap()
    };
    let summary = |tl: &mut Timeline| {
        let r = tl.sim().report();
        (r.trace_hash, r.serial)
    };
    let mut tl = new();
    tl.run_until(300 * PS_PER_MS);
    tl.inject("btn", Action::Press).unwrap();
    tl.run_until(800 * PS_PER_MS);
    let reference = summary(&mut tl);
    assert_eq!(reference.1["uno"], "released\r\npressed\r\n");
    tl.seek(100 * PS_PER_MS).unwrap();
    tl.run_until(800 * PS_PER_MS);
    assert_eq!(summary(&mut tl), reference, "the press is replayed");
    tl.seek(200 * PS_PER_MS).unwrap();
    tl.inject("btn", Action::Press).unwrap();
    tl.seek(300 * PS_PER_MS).unwrap();
    tl.run_until(800 * PS_PER_MS);
    assert_ne!(
        summary(&mut tl),
        reference,
        "the press at 300 ms was another future"
    );
}

/// HC-SR04 echo timed by pulseIn, digit shifted into a 74HC595 that drives a 7-segment display.
#[test]
fn shift_7seg_shows_the_sonar_distance() {
    let r = run("shift-7seg", "1.6s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let serial = r["serial"]["uno"].as_str().unwrap();
    let mut digits: Vec<&str> = serial.lines().collect();
    digits.dedup();
    // 42 cm, 75 cm from 600 ms, 8 cm from 1200 ms.
    assert_eq!(digits, ["digit 4", "digit 7", "digit 0"]);
    let ma = |seg: &str| r["leds_ma"][format!("disp.{seg}")].as_f64().unwrap();
    for seg in ["A", "B", "C", "D", "E", "F"] {
        assert!(ma(seg) > 5.0, "segment {seg}: {} mA", ma(seg));
    }
    assert_eq!((ma("G"), ma("DP")), (0.0, 0.0));
    // Common-anode digit on the same wiring: COM to 5 V, so the low outputs (G, DP) light.
    let dir = variant("shift-7seg", "ca", |d| {
        let p = d.join("project.json");
        edit_file(&p, "core/seg7-056-cc-red", "core/seg7-056-ca-red");
        edit_file(
            &p,
            "\"a\": \"disp.COM\",\n      \"b\": \"uno.GND\"",
            "\"a\": \"disp.COM\",\n      \"b\": \"uno.5V\"",
        );
    });
    let r = run_dir(&dir, "1.6s");
    let ma = |seg: &str| r["leds_ma"][format!("disp.{seg}")].as_f64().unwrap();
    assert!(
        ma("G") > 5.0 && ma("A") == 0.0,
        "G {} A {}",
        ma("G"),
        ma("A")
    );
}

/// PIR → active-low relay module switching a 9 V lamp; RGB status LED; contact current check.
#[test]
fn relay_pir_switches_the_lamp() {
    let r = run("relay-pir", "2s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["uno"],
        "idle: lamp off\r\nmotion: lamp on\r\nidle: lamp off\r\n"
    );
    assert_eq!(r["leds_ma"]["lamp"], 0.0);
    // Motion at 500 ms, held 1 s by the PIR.
    let on = run("relay-pir", "1s");
    let lamp = on["leds_ma"]["lamp"].as_f64().unwrap();
    assert!((15.0..20.0).contains(&lamp), "{lamp} mA");
    assert!(on["leds_ma"]["rgb.R"].as_f64().unwrap() > 5.0);
    assert_eq!(on["leds_ma"]["rgb.G"], 0.0);
    let dir = variant("relay-pir", "short", |d| {
        let p = d.join("project.json");
        edit_file(&p, "\"ohms\": 330", "\"ohms\": 10");
        edit_file(
            &p,
            "\"kind\": \"core/relay-module-5v\",",
            "\"kind\": \"core/relay-module-5v\", \"params\": { \"i_contact_max\": 0.1 },",
        );
    });
    let c = codes(&run_dir(&dir, "1s"));
    assert!(c.contains(&"CONTACT_OVERCURRENT".to_string()), "{c:?}");
}

/// A trap in setup() with nothing else scheduled is still reported (it used to end the run
/// silently).
#[test]
fn a_firmware_trap_in_setup_is_reported() {
    let dir = variant("blink", "trap", |d| {
        std::fs::write(
            d.join("firmware/uno/sketch.ino"),
            "void setup() { __builtin_trap(); }\nvoid loop() {}\n",
        )
        .unwrap();
    });
    assert_eq!(codes(&run_dir(&dir, "10ms")), ["FIRMWARE_HALTED"]);
}

/// math.h in fast mode: values a sketch prints match the host's libm to the printed digits.
#[test]
fn fast_mode_math_functions() {
    let dir = variant("blink", "math", |d| {
        std::fs::write(
            d.join("firmware/uno/sketch.ino"),
            "void setup() {\n  Serial.begin(115200);\n  Serial.println(sin(2.5), 9);\n  Serial.println(cos(-7.9), 9);\n  Serial.println(atan2(-0.3, -1.7), 9);\n  Serial.println(exp(3.3), 9);\n  Serial.println(log(0.07), 9);\n  Serial.println(pow(2.0, 0.5), 9);\n  Serial.println(asin(0.99), 9);\n  Serial.println(tan(1.2), 9);\n}\nvoid loop() { delay(1000); }\n",
        )
        .unwrap();
    });
    let r = run_dir(&dir, "50ms");
    let got: Vec<f64> = r["serial"]["uno"]
        .as_str()
        .unwrap()
        .lines()
        .map(|l| l.parse().unwrap())
        .collect();
    let want = [
        2.5f64.sin(),
        (-7.9f64).cos(),
        (-0.3f64).atan2(-1.7),
        3.3f64.exp(),
        0.07f64.ln(),
        2f64.sqrt(),
        0.99f64.asin(),
        1.2f64.tan(),
    ];
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= 2e-9 * w.abs().max(1.0), "{g} vs {w}");
    }
}

/// LM35 and TMP36 outputs follow the live temperature (10 mV/°C, TMP36 offset 0.5 V).
#[test]
fn analog_temperature_sensors() {
    let dir = variant("blink", "lm35", |d| {
        std::fs::write(
            d.join("project.json"),
            r#"{ "format": 1, "name": "lm35",
              "parts": [ { "id": "uno", "kind": "uno", "x": 0, "y": 0 },
                         { "id": "a", "kind": "core/lm35", "params": { "temp_c": 31.5 }, "x": 400, "y": 0 },
                         { "id": "b", "kind": "core/tmp36", "params": { "temp_c": -10 }, "x": 400, "y": 100 } ],
              "wires": [ { "id": "w1", "a": "a.VCC", "b": "uno.5V" }, { "id": "w2", "a": "a.GND", "b": "uno.GND" },
                         { "id": "w3", "a": "a.VOUT", "b": "uno.A0" }, { "id": "w4", "a": "b.VCC", "b": "uno.5V" },
                         { "id": "w5", "a": "b.GND", "b": "uno.GND" }, { "id": "w6", "a": "b.VOUT", "b": "uno.A1" } ] }"#,
        )
        .unwrap();
        std::fs::write(
            d.join("firmware/uno/sketch.ino"),
            "void setup() { Serial.begin(115200); }\nvoid loop() {\n  Serial.print(analogRead(A0) * 500.0 / 1024, 1);\n  Serial.print(' ');\n  Serial.println((analogRead(A1) * 5.0 / 1024 - 0.5) * 100, 0);\n  delay(100);\n}\n",
        )
        .unwrap();
        let _ = std::fs::remove_file(d.join("stimuli/default.json"));
    });
    let r = run_dir(&dir, "150ms");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    // 315 mV → code 64 → 31.3 °C (ADC step 0.49 °C); 0.4 V → -10 °C.
    assert_eq!(r["serial"]["uno"], "31.3 -10\r\n31.3 -10\r\n");
}

/// BMP280 through BMP280.h (Bosch compensation) and MPU-6050 raw registers on one bus.
#[test]
fn i2c_sensors_read_pressure_temperature_and_tilt() {
    let r = run("i2c-sensors", "1s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let s = r["serial"]["uno"].as_str().unwrap();
    assert!(
        s.starts_with("T 21.50 C  P 1002.3 hPa  tilt 0.0  gz 0.0\r\n"),
        "{s}"
    );
    // From 450 ms: 30 °C, tilted 30° about Y, turning at -45 °/s.
    assert!(
        s.ends_with("T 30.00 C  P 1002.3 hPa  tilt 30.0  gz -45.0\r\n"),
        "{s}"
    );
}

/// Stepper.h drives the 28BYJ-48 through the ULN2003 to the pot's angle; too fast warns.
#[test]
fn stepper_follows_the_pot() {
    let r = run("stepper", "6.5s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(r["serial"]["uno"], "at 90 deg\r\nat 269 deg\r\n");
    assert_eq!(r["actuators"]["motor"]["angle_deg"], 269.0);
    // The coils draw ~200 mA from the 5 V rail while held.
    let ma = r["supplies"][0]["i_ma"].as_f64().unwrap();
    assert!((180.0..220.0).contains(&ma), "{ma} mA");
    let dir = variant("stepper", "fast", |d| {
        edit_file(
            &d.join("firmware/uno/sketch.ino"),
            "setSpeed(10)",
            "setSpeed(30)",
        );
    });
    assert_eq!(codes(&run_dir(&dir, "1s")), ["STEPPER_SKIPPING"]);
}

/// DHT22 single-wire frames decoded by DHT.h, shown on the LCD, negative temperature included.
#[test]
fn dht22_reads_temperature_and_humidity() {
    let r = run("dht-lcd", "4.5s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["uno"],
        "T 22.5 C  RH 45.0 %\r\nT 22.5 C  RH 45.0 %\r\nT -7.3 C  RH 81.4 %\r\n"
    );
    assert_eq!(r["displays"]["lcd"]["rows"][0], "T -7.3 C        ");
    // DHT11 on the same wiring: whole numbers, no negative temperatures.
    let dir = variant("dht-lcd", "dht11", |d| {
        edit_file(
            &d.join("project.json"),
            "core/dht22-module",
            "core/dht11-module",
        );
        edit_file(&d.join("firmware/uno/sketch.ino"), "DHT22", "DHT11");
    });
    let r = run_dir(&dir, "4.5s");
    assert!(
        r["serial"]["uno"]
            .as_str()
            .unwrap()
            .ends_with("T 0.0 C  RH 81.0 %\r\n")
    );
}

#[test]
fn rtc_clock_ticks_and_rolls_over() {
    let r = run("rtc-clock", "0.5s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["uno"],
        "RTC lost power\r\nRTC 25.00 C\r\n2026-01-01 12:00:00 Thu\r\n"
    );
    assert_eq!(r["displays"]["disp"]["rows"][0], "12:00");
    // Started at 2030-06-15 23:59:59: midnight, a Sunday, and no colon on odd seconds.
    let dir = variant("rtc-clock", "midnight", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"core/ds3231-rtc\",",
            "\"kind\": \"core/ds3231-rtc\", \"params\": { \"start_unix\": 1907798399, \"temp_c\": -3.3 },",
        );
    });
    let r = run_dir(&dir, "1.5s");
    assert!(
        r["serial"]["uno"]
            .as_str()
            .unwrap()
            .ends_with("RTC -3.25 C\r\n2030-06-15 23:59:59 Sat\r\n2030-06-16 00:00:00 Sun\r\n")
    );
    assert_eq!(r["displays"]["disp"]["rows"][0], "00:00");
}

#[test]
fn keypad_lock_beeps_through_the_transistor() {
    let r = run("keypad-buzzer", "0.65s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    assert_eq!(
        r["serial"]["uno"],
        "key 1\r\nkey 7\r\nkey D\r\nkey #\r\nopen\r\n"
    );
    assert_eq!(r["actuators"]["bz"]["hz"], 2300.0);
    let r = run("keypad-buzzer", "1.1s");
    assert!(
        r["serial"]["uno"]
            .as_str()
            .unwrap()
            .ends_with("key 2\r\nkey #\r\nwrong\r\n")
    );
    assert_eq!(r["actuators"]["bz"]["hz"], 0.0);
}

#[test]
fn input_modules_read_back() {
    let r = run("analog-inputs", "1.05s");
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let lines: Vec<&str> = r["serial"]["uno"].as_str().unwrap().lines().collect();
    assert_eq!(lines[0], "joy 1023,0 down  enc 0 up  soil 808 dry  water 0");
    assert_eq!(
        lines[1],
        "joy 1023,0 down  enc 3 down  soil 808 dry  water 0"
    );
    assert_eq!(
        lines[3],
        "joy 1023,0 down  enc 1 down  soil 522 wet  water 358"
    );
}

#[test]
fn servo_arm_follows_the_pots_in_both_modes() {
    let fast = run("servo-arm", "1s");
    assert!(codes(&fast).is_empty(), "{:?}", codes(&fast));
    let dir = variant("servo-arm", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    let accurate = run_dir(&dir, "1s");
    for r in [&fast, &accurate] {
        let m = &r["mech"];
        let deg = |j: &str| m["joints_deg"][j].as_f64().unwrap();
        // Shoulder at 180° (+90: upper arm up), elbow at 0° (−90: forearm level again).
        assert!((deg("shoulder") - 90.0).abs() < 1.5, "{m}");
        assert!((deg("elbow") + 90.0).abs() < 1.5, "{m}");
        let p = &m["bodies"]["fore"]["pos"];
        let (x, y) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
        assert!((x - 0.04).abs() < 3e-3 && (y - 0.15).abs() < 3e-3, "{m}");
    }
    // The joints' torque is servo current: holding the arm up costs little, the slews more.
    let bat = |r: &serde_json::Value| r["supplies"][2]["avg_ma"].as_f64().unwrap();
    assert!(bat(&fast) > 60.0, "{}", fast["supplies"]);
    // A 0.5 kg forearm is too heavy for the shoulder's SG90: it stalls at stall current.
    let dir = variant("servo-arm", "heavy", |d| {
        edit_file(
            &d.join("project.json"),
            "\"mass_kg\": 0.02",
            "\"mass_kg\": 0.5",
        );
    });
    let heavy = run_dir(&dir, "1s");
    let stall = (heavy["diagnostics"].as_array().unwrap().iter())
        .find(|d| d["code"] == "SERVO_STALLED")
        .unwrap_or_else(|| panic!("{}", heavy["diagnostics"]));
    assert_eq!(stall["entity"], "s1");
    assert!(stall["t_ms"].as_f64().unwrap() > 200.0, "{stall}");
    assert!(heavy["mech"]["joints_deg"]["shoulder"].as_f64().unwrap() < -45.0);
    let s1 = &heavy["op"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "s1")
        .unwrap();
    assert!(s1["i_ma"].as_f64().unwrap() > 600.0, "{s1}");
    // The pack peaks at ~1.35 A only while s2 slews (~0.3 s): not a continuous overload.
    assert!(!codes(&heavy).contains(&"BATTERY_OVERCURRENT".to_string()));
    // A joint bound to a part that is not a servo is refused.
    let dir = variant("servo-arm", "badservo", |d| {
        edit_file(
            &d.join("project.json"),
            "\"servo\": \"s2\"",
            "\"servo\": \"pot2\"",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("`pot2` is not a servo"));
}

#[test]
fn lt_check_fails_on_a_bench_whose_parts_collide() {
    let check = |example: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lt"))
            .args(["check", &format!("../../examples/{example}")])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        (out.status.success(), said)
    };
    let (ok, said) = check("servo-arm");
    assert!(
        !ok && said.contains("shoulder at -4.9°: base meets upper"),
        "{said}"
    );
    assert_eq!(check("robot-car"), (true, "no collisions\n".into()));
}

/// Every example with a robot on its bench goes out as a URDF and comes back joint for joint.
#[test]
fn lt_urdf_exports_the_examples_robots() {
    let out = std::env::temp_dir().join(format!("lt-urdf-{}", std::process::id()));
    let mut robots = 0;
    for dir in std::fs::read_dir("../../examples").unwrap() {
        let dir = dir.unwrap().path();
        let json = std::fs::read_to_string(dir.join("project.json")).unwrap();
        let project = app_core::Project::from_json(&json).unwrap();
        let Some(mech) = project.mech.filter(|m| !m.joints.is_empty()) else {
            continue;
        };
        robots += 1;
        let to = out.join(&project.name);
        let lt = |args: &[&std::ffi::OsStr]| {
            let run = Command::new(env!("CARGO_BIN_EXE_lt"))
                .arg("urdf")
                .args(args)
                .output();
            let run = run.unwrap();
            assert!(run.status.success(), "{}: {run:?}", dir.display());
        };
        lt(&[dir.as_ref(), "--out".as_ref(), to.as_ref()]);
        let bench = to.join("bench.json");
        let urdf = to.join(format!("{}.urdf", project.name));
        lt(&[urdf.as_ref(), "--mech".as_ref(), bench.as_ref()]);
        let back: physics::Mech =
            serde_json::from_str(&std::fs::read_to_string(bench).unwrap()).unwrap();
        assert_eq!(back.joints.len(), mech.joints.len(), "{}", dir.display());
    }
    assert!(robots >= 8, "{robots}");
    std::fs::remove_dir_all(out).unwrap();
}

/// The quad flies its two steps, hovering on what the static check worked out.
#[test]
fn the_quad_flies_to_its_points() {
    let run = |bat: bool| {
        let json = std::fs::read_to_string("../../examples/quad/project.json").unwrap();
        let mut project = app_core::Project::from_json(&json).unwrap();
        if !bat {
            let gone = app_core::Command::RemovePart { id: "bat".into() };
            project.apply(gone).unwrap();
        }
        let hover = app_core::drone::report(&project).ok().and_then(|r| r.hover);
        let mut sim = app_core::Simulator::new(project, &Default::default(), vec![]).unwrap();
        sim.run_until(if bat { 8000 } else { 500 } * sim_core::PS_PER_MS);
        (sim.report().mech.unwrap().flight.unwrap(), hover)
    };
    let (f, hover) = run(true);
    let h = hover.unwrap();
    assert!((f.throttle / h.throttle - 1.0).abs() < 0.03, "{f:?} {h:?}");
    assert!(
        (f.current_a / h.current_a - 1.0).abs() < 0.03,
        "{f:?} {h:?}"
    );
    assert_eq!(f.steps.len(), 2);
    assert!(
        f.steps.iter().all(|s| s.settled_s.is_some_and(|t| t < 1.5)),
        "{f:?}"
    );
    // Without its battery it stays on the ground.
    let (f, _) = run(false);
    assert!(f.offset[1].abs() < 0.005 && f.used_mah == 0.0, "{f:?}");
}

/// The reference quad (M1c: within 10% of a hand calculation at the pack's nominal 11.1 V).
#[test]
fn lt_drone_agrees_with_the_reference_calculation() {
    let dir = std::path::Path::new("../../examples/quad/project.json");
    let mut project = app_core::Project::from_json(&std::fs::read_to_string(dir).unwrap()).unwrap();
    let r = app_core::drone::report(&project).unwrap();
    let h = r.hover.as_ref().unwrap();
    // 0.5 kg, 1.226 N a rotor: 10 744 rpm, 12.4 mN·m, 3.78 A at 4.90 V, so 77.1 W with the 3 W
    // of electronics: 6.95 A. 1.5 Ah last 12.95 min at that, 11.07 with Peukert's 1.05 above C/5.
    for (what, got, want) in [
        ("rpm", h.rpm, 10_744.0),
        ("W", h.power_w, 77.1),
        ("min", h.flight_min, 11.07),
    ] {
        assert!((got / want - 1.0).abs() < 0.1, "{what}: {got} vs {want}");
    }
    // Averaged over the discharge the current is the nominal one; now, fully charged, less.
    assert!(h.current_a < 6.95 && h.current_a > 6.95 * 0.88, "{h:?}");
    // At 62 A the 20 mΩ pack sags to 11.34 V: 19 690 rpm need 11.2 V, and lift 5 times the weight.
    assert!((r.tw - 4.96).abs() < 0.1 && r.warnings.is_empty(), "{r:?}");
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["drone", "../../examples/quad"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("4.96 times the weight"),
        "{said}"
    );
    // Without its battery part the drone lets go of it, and says so.
    let gone = app_core::Command::RemovePart { id: "bat".into() };
    project.apply(gone).unwrap();
    let e = app_core::drone::report(&project).unwrap_err();
    assert!(e.contains("names no battery"), "{e}");
}

/// The reference URDF arm in place of servo-arm's: the sketch asks for ±90°, past both joints'
/// limits, and they hold.
#[test]
fn an_imported_urdf_arm_stays_within_its_limits() {
    let dir = variant("servo-arm", "urdf", |d| {
        let out = d.join("bench.json");
        let urdf = "../../tests/urdf/demo_arm/urdf/arm.urdf";
        let run = Command::new(env!("CARGO_BIN_EXE_lt"))
            .args(["urdf", urdf, "--mech", out.to_str().unwrap()])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success(), "{run:?}");
        assert!(
            said.contains("joint shoulder: Revolute, base → upper"),
            "{said}"
        );
        // Every link is described well enough, and the empty tool frame weighs nothing.
        assert!(!said.contains("note:"), "{said}");
        let read = |p: &std::path::Path| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
        };
        let (mut mech, file) = (read(&out), d.join("project.json"));
        for (j, servo) in [(0, "s1"), (1, "s2")] {
            mech["joints"][j]["servo"] = servo.into();
        }
        let mut project = read(&file);
        project["mech"] = mech;
        std::fs::write(file, project.to_string()).unwrap();
    });
    // Before the pots move (0.3 s) the arm is held straight out, at the URDF's zero (the
    // sketch's `map` gives 89°, so it dips a degree per joint).
    let start = run_dir(&dir, "0.25s");
    let cover = &start["mech"]["bodies"]["cover"]["pos"];
    for (k, want) in [0.16, 0.089, 0.0].into_iter().enumerate() {
        assert!((cover[k].as_f64().unwrap() - want).abs() < 7e-3, "{cover}");
    }
    let end = run_dir(&dir, "1.5s");
    let deg = |j: &str| end["mech"]["joints_deg"][j].as_f64().unwrap();
    assert!((deg("shoulder") - 60.0).abs() < 1.5, "{}", end["mech"]);
    assert!((deg("elbow") + 80.0).abs() < 1.5, "{}", end["mech"]);
}

#[test]
fn robot_car_drives_and_spins_in_both_modes() {
    let fast = run("robot-car", "1s");
    // The start draws both motors' stall current at once (~1.3 A) for less than the pack's
    // continuous-rating window: nothing to report.
    assert!(codes(&fast).is_empty(), "{:?}", codes(&fast));
    let dir = variant("robot-car", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    let accurate = run_dir(&dir, "1s");
    for r in [&fast, &accurate] {
        // TT motors on ~5 V: ~139 rpm, so 33 mm wheels roll at ~0.48 m/s, straight along +x.
        for m in ["ml", "mr"] {
            let rpm = r["actuators"][m]["rpm"].as_f64().unwrap();
            assert!((rpm - 139.0).abs() < 10.0, "{m}: {rpm} rpm");
        }
        let p = &r["mech"]["bodies"]["chassis"]["pos"];
        let (x, z) = (p[0].as_f64().unwrap(), p[2].as_f64().unwrap());
        assert!((x - 0.45).abs() < 0.03 && z.abs() < 5e-3, "{p}");
        // On the floor: both tyres and the caster touch the ground, nothing else.
        let c = &r["mech"]["contacts"];
        assert_eq!(
            c,
            &serde_json::json!([
                ["ground", "wheel_l"],
                ["ground", "wheel_r"],
                ["ground", "caster"]
            ]),
        );
    }
    // Then half a second of spinning in place (left wheel forward) turns it right by > 90°.
    let spun = run("robot-car", "1500ms");
    let q = &spun["mech"]["bodies"]["chassis"]["quat"];
    let yaw = 2.0 * q[1].as_f64().unwrap().abs().asin().to_degrees();
    assert!(
        yaw > 90.0 && q[1].as_f64().unwrap() < 0.0,
        "{yaw}° from {q}"
    );
    // The bench feeds the mounted sensors: the left wheel's KY-040 counts ~2.2 turns × 20
    // detents going forward, and the chassis MPU-6050 sees the right turn as negative yaw.
    let serial = spun["serial"]["uno"].as_str().unwrap();
    let field = |line: &str, key: &str| -> f64 {
        let rest = &line[line.find(key).unwrap() + key.len() + 1..];
        rest.split_whitespace().next().unwrap().parse().unwrap()
    };
    let first = |phase: &str| serial.lines().find(|l| l.starts_with(phase)).unwrap();
    let enc = field(first("spin"), "enc");
    assert!((enc - 44.0).abs() <= 4.0, "{serial}");
    let last_spin = serial.lines().rfind(|l| l.starts_with("spin")).unwrap();
    let yaw_rate = field(last_spin, "yaw");
    assert!(yaw_rate < -150.0, "{serial}");
    // A wheel joint bound to a part that is not a DC motor is refused.
    let dir = variant("robot-car", "badmotor", |d| {
        edit_file(
            &d.join("project.json"),
            "\"motor\": \"ml\"",
            "\"motor\": \"drv\"",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("`drv` is not a DC motor"));
    // A left wheel jammed by its joint's limits: the motor stalls. Behind the L298N's ~2 V drop
    // its stall current is ~0.7 A, so the pack stays within its rating.
    let dir = variant("robot-car", "jammed", |d| {
        edit_file(
            &d.join("project.json"),
            "\"motor\": \"ml\"",
            "\"motor\": \"ml\", \"limits_deg\": [-5, 5]",
        );
    });
    let jammed = run_dir(&dir, "1s");
    let stall = (jammed["diagnostics"].as_array().unwrap().iter())
        .find(|d| d["code"] == "MOTOR_STALLED")
        .unwrap_or_else(|| panic!("{}", jammed["diagnostics"]));
    assert_eq!(stall["entity"], "ml");
    assert_eq!(codes(&jammed), ["MOTOR_STALLED"]);
    // An encoder rides a joint, not a body.
    let dir = variant("robot-car", "badmount", |d| {
        edit_file(
            &d.join("project.json"),
            "\"part\": \"enc\",\n        \"joint\": \"left\"",
            "\"part\": \"enc\",\n        \"body\": \"chassis\"",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("an encoder a joint"));
}

#[test]
fn bumper_car_backs_off_the_wall_in_both_modes() {
    let accurate = variant("bumper-car", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    for r in [run("bumper-car", "1500ms"), run_dir(&accurate, "1500ms")] {
        // Backing off a spinning-forward motor overruns the bridge: the solver must still settle.
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        // The bumper's front is 0.3 m from the wall: ~0.64 s at ~0.48 m/s.
        let serial = r["serial"]["uno"].as_str().unwrap();
        let at: f64 = serial
            .split("bump at ")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!((at - 640.0).abs() < 60.0, "{serial}");
        assert!(serial.contains("clear turn\r\nstop"), "{serial}");
        // Backed off and turned: the bumper no longer touches the wall.
        let x = r["mech"]["bodies"]["chassis"]["pos"][0].as_f64().unwrap();
        assert!(x < 0.15, "x {x}");
        let c = r["mech"]["contacts"].as_array().unwrap();
        assert!(
            !c.iter().any(|p| p[0] == "bumper" || p[1] == "bumper"),
            "{c:?}"
        );
    }
    // Without the wall nothing presses the switch.
    let open = variant("bumper-car", "nowall", |d| {
        edit_file(
            &d.join("project.json"),
            "0.4,\n          0.06",
            "5.0,\n          0.06",
        );
    });
    let r = run_dir(&open, "1s");
    assert!(
        !r["serial"]["uno"]
            .as_str()
            .unwrap_or_default()
            .contains("bump"),
        "{r}"
    );
    // A switch rides a body, not a joint.
    let bad = variant("bumper-car", "badmount", |d| {
        edit_file(
            &d.join("project.json"),
            "\"part\": \"bump\",\n        \"body\": \"bumper\"",
            "\"part\": \"bump\",\n        \"joint\": \"left\"",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", bad.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("a ranger or a line sensor rides a body")
    );
}

#[test]
fn sonar_car_ranges_the_wall_and_brakes_in_both_modes() {
    let accurate = variant("sonar-car", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    for r in [run("sonar-car", "2s"), run_dir(&accurate, "2s")] {
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let serial = r["serial"]["uno"].as_str().unwrap();
        let cm: Vec<f64> = (serial.lines())
            .filter_map(|l| l.strip_suffix(" cm")?.parse().ok())
            .collect();
        // The bench measures from the module's centre to the wall's face: 0.59 − 0.085 m.
        assert!((cm[0] - 50.5).abs() < 0.5, "{serial}");
        assert!(cm.windows(2).all(|w| w[1] <= w[0]), "closing in: {serial}");
        let brake: f64 = (serial.split("brake at ").nth(1).unwrap())
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!((12.0..15.0).contains(&brake), "{serial}");
        // Both inputs low brake it through a low-side switch and a flyback diode until the
        // back-EMF drops under their ~1.9 V, then it rolls on a little: it stops short of the
        // wall (it coasted to ~7 cm before the module had its diodes).
        let last = *cm.last().unwrap();
        assert!(last > 8.5 && last < brake, "{serial}");
        let c = r["mech"]["contacts"].as_array().unwrap();
        assert!(!c.iter().any(|p| p[0] == "wall" || p[1] == "wall"), "{c:?}");
    }
}

#[test]
fn line_follower_tracks_the_tape_in_both_modes() {
    let accurate = variant("line-follower", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    for r in [run("line-follower", "1800ms"), run_dir(&accurate, "1800ms")] {
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let serial = r["serial"]["uno"].as_str().unwrap();
        let last = serial.lines().last().unwrap();
        let n = |side: &str| -> u32 {
            (last
                .split(side)
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap())
            .parse()
            .unwrap()
        };
        // It starts square to the axes over a tape that veers 8° left: one turn left onto it,
        // then right turns as it weaves along the tape's left edge.
        assert!(n("L ") >= 1 && n("R ") >= 1, "{serial}");
        let p = &r["mech"]["bodies"]["chassis"]["pos"];
        let (x, z) = (p[0].as_f64().unwrap(), p[2].as_f64().unwrap());
        let t = 8f64.to_radians();
        // Off the tape's centreline: ~5 mm, where driving straight on would be ~11 cm.
        let off = x * t.sin() + z * t.cos();
        assert!(x > 0.7 && off.abs() < 0.01, "{x} {z} {off}");
    }
}

#[test]
fn obstacle_car_sees_a_white_wall_sooner_than_a_dark_one() {
    let accurate = variant("obstacle-car", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    let dark = variant("obstacle-car", "dark", |d| {
        edit_file(
            &d.join("project.json"),
            "\"reflectance\": 0.9",
            "\"reflectance\": 0.1",
        );
    });
    let seen = |r: &serde_json::Value| -> f64 {
        let serial = r["serial"]["uno"].as_str().unwrap();
        assert!(serial.contains("clear"), "{serial}");
        (serial
            .split("obstacle at ")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap())
        .parse()
        .unwrap()
    };
    let mut white = vec![];
    for r in [run("obstacle-car", "3s"), run_dir(&accurate, "3s")] {
        // The reversal no longer reads as a stall: the window opens once the wheel slows.
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let c = r["mech"]["contacts"].as_array().unwrap();
        assert!(!c.iter().any(|p| p[0] == "wall" || p[1] == "wall"), "{c:?}");
        // It spun away from the wall: heading about 90° left.
        let q = &r["mech"]["bodies"]["chassis"]["quat"];
        let yaw = 2.0 * q[1].as_f64().unwrap().atan2(q[3].as_f64().unwrap());
        assert!(yaw.to_degrees() > 60.0, "{yaw}");
        white.push(seen(&r));
    }
    // 40.5 cm to the wall and a 10 cm reach for white: 30.5 cm at ~0.45 m/s, ~0.69 s in.
    assert!(
        white.iter().all(|&t| (650.0..730.0).contains(&t)),
        "{white:?}"
    );
    // A dark wall (0.1) sends back a ninth of the light: reach sqrt(1/9), ~3.3 cm.
    let r = run_dir(&dark, "3s");
    assert!(seen(&r) > white[0] + 100.0, "{} {white:?}", seen(&r));
    let c = r["mech"]["contacts"].as_array().unwrap();
    assert!(!c.iter().any(|p| p[0] == "wall" || p[1] == "wall"), "{c:?}");
}

#[test]
fn pid_line_follower_settles_on_the_tape_in_both_modes() {
    let accurate = variant("line-follower-pid", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\",",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 },",
        );
    });
    for r in [run("line-follower-pid", "2s"), run_dir(&accurate, "2s")] {
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let serial = r["serial"]["uno"].as_str().unwrap();
        let err: Vec<i32> = (serial.lines())
            .filter_map(|l| l.strip_prefix("err ")?.parse().ok())
            .collect();
        // Square to the axes over a tape veering 8° left, it first sees the line to its left
        // (783 counts: one board on black, the other on white), then settles within one step
        // of the 16-ray spot each side (~49 counts a board, ~98 between the two).
        assert!(err[1] > 500, "{serial}");
        assert!(err[14..].iter().all(|e| e.abs() <= 100), "{serial}");
        let p = &r["mech"]["bodies"]["chassis"]["pos"];
        let (x, z) = (p[0].as_f64().unwrap(), p[2].as_f64().unwrap());
        let t = 8f64.to_radians();
        let off = x * t.sin() + z * t.cos();
        assert!(x > 0.7 && off.abs() < 0.002, "{x} {z} {off}");
        // Heading along the tape, not weaving across it.
        let q = &r["mech"]["bodies"]["chassis"]["quat"];
        let yaw = 2.0 * q[1].as_f64().unwrap().atan2(q[3].as_f64().unwrap());
        assert!((yaw.to_degrees() - 8.0).abs() < 1.0, "{}", yaw.to_degrees());
    }
}

#[test]
fn the_text_report_says_what_turns_each_bench_joint() {
    let text = |dir: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_lt"))
            .args(["run", dir.to_str().unwrap(), "--for", "100ms"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let car = text(&examples().join("sonar-car"));
    for line in [
        "--- bench ---",
        "joint caster (revolute): free at",
        "joint sonar (fixed): rigid\n",
        "mount sonar on sonar\n",
    ] {
        assert!(car.contains(line), "{line}\n{car}");
    }
    assert!(car.contains("joint left (revolute): motor ml at"), "{car}");
    let gear = text(&examples().join("gear-arm"));
    assert!(
        gear.contains("joint output (revolute): gear ×-0.5 from input at"),
        "{gear}"
    );
    // A servo removed by hand leaves its joint free, which the summary shows.
    let dir = variant("servo-arm", "noservo", |d| {
        edit_file(&d.join("project.json"), "\"servo\": \"s2\",", "");
    });
    let arm = text(&dir);
    assert!(
        arm.contains("joint shoulder (revolute): servo s1 at"),
        "{arm}"
    );
    assert!(arm.contains("joint elbow (revolute): free at"), "{arm}");
}

#[test]
fn gear_arm_turns_half_as_far_the_other_way_in_both_modes() {
    let accurate = variant("gear-arm", "accurate", |d| {
        edit_file(
            &d.join("project.json"),
            "\"kind\": \"uno\"",
            "\"kind\": \"uno\", \"params\": { \"accurate\": 1 }",
        );
    });
    for dir in [examples().join("gear-arm"), accurate] {
        // Level at the start, the SG90 holding the arm through the mesh.
        let r = run_dir(&dir, "400ms");
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let j = &r["mech"]["joints_deg"];
        assert!(j["output"].as_f64().unwrap().abs() < 1.0, "{j}");
        // Servo +60°: the arm settles −30°.
        let r = run_dir(&dir, "1500ms");
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let j = &r["mech"]["joints_deg"];
        let (i, o) = (j["input"].as_f64().unwrap(), j["output"].as_f64().unwrap());
        assert!((i - 60.0).abs() < 1.0 && (o + 30.0).abs() < 1.0, "{j}");
    }
    // The driven shaft turns only through the mesh.
    let bad = variant("gear-arm", "badgear", |d| {
        edit_file(
            &d.join("project.json"),
            "\"limits_deg\": [",
            "\"servo\": \"s1\", \"limits_deg\": [",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", bad.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("driven through one mesh only"));
}

#[test]
fn gearbox_reports_the_hand_computed_output_speed_and_torque() {
    // TT gear motor (core/dc-gear-motor-tt): r, k, friction, built-in gear; 6 V bench supply.
    let (r, k, f, g, v) = (4.0, 0.00537, 8e-7, 48.0, 6.0);
    // Two stages, −1/3 then −1/4, and a brake of 1 N·m per rad/s on the output.
    let (r1, r2, c) = (-0.3333333, -0.25, 1.0);
    let ratio: f64 = r1 * r2;
    // Steady state: the motor's torque at the input, g·(k·i − f·g·ω) with i = (v − k·g·ω)/r,
    // equals the brake seen through the train, ratio²·c·ω.
    let w = g * k * v / r / (g * g * k * k / r + g * g * f + ratio * ratio * c);
    let rpm = |w: f64| w * 60.0 / std::f64::consts::TAU;
    let rep = run("gearbox", "2s");
    assert!(codes(&rep).is_empty(), "{:?}", codes(&rep));
    let m = &rep["mech"];
    let at = |key: &str, j: &str| m[key][j].as_f64().unwrap();
    let close = |got: f64, want: f64| (got - want).abs() <= 0.002 * want.abs() + 0.05;
    for (j, want) in [("input", w), ("middle", r1 * w), ("output", ratio * w)] {
        assert!(close(at("joints_rpm", j), rpm(want)), "{j}: {m}");
    }
    // The output delivers c·ω_out; the middle shaft carries it at the second stage's ratio.
    let (out, mid) = (c * ratio * w, c * ratio * w * r2);
    assert!((at("joints_nm", "output") - out).abs() < 2e-3, "{m}");
    assert!((at("joints_nm", "middle") - mid).abs() < 2e-3, "{m}");
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args([
            "run",
            examples().join("gearbox").to_str().unwrap(),
            "--for",
            "2s",
        ])
        .output()
        .unwrap();
    let summary = String::from_utf8_lossy(&out.stdout);
    assert!(summary.contains(", 12.1 rpm, 1.268 N·m"), "{summary}");
    // A brake fights a servo's position loop: refused.
    let bad = variant("gear-arm", "brake", |d| {
        edit_file(
            &d.join("project.json"),
            "\"servo\": \"s1\",",
            "\"servo\": \"s1\", \"damping\": 0.1,",
        );
    });
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", bad.to_str().unwrap(), "--for", "0.1s"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("without a servo"));
}

fn battery_avg_ma(r: &serde_json::Value) -> f64 {
    let bat = r["supplies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "bat");
    bat.unwrap()["avg_ma"].as_f64().unwrap()
}

/// Battery life with sleep (§5.5): an ESP32 off USB wakes for 100 ms each second from deep
/// sleep, booting afresh each time; the battery's average current matches the hand
/// calculation 0.1 × (50 mA board + 5.3 mA LED) + 0.9 × 10 mA = 14.5 mA, within 10%.
#[test]
fn esp32_deep_sleep_boots_afresh_and_the_battery_sees_the_duty_cycle() {
    let r = run("esp32-deep-sleep", "3s");
    assert_eq!(r["serial"]["esp32"], "awake at 0\r\n".repeat(3));
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
    let (avg, hand) = (battery_avg_ma(&r), 0.1 * (50.0 + 5.3) + 0.9 * 10.0);
    assert!((avg / hand - 1.0).abs() < 0.1, "{avg} mA vs {hand} mA");
}

/// An Uno off USB sleeps in power-down until INT0 wakes it, in both CPU modes: 34 mA asleep,
/// plus 2 × 100 ms of LED flash (46 mA board + ~10 mA LED) over 2 s ≈ 36.2 mA.
#[test]
fn uno_sleeps_until_the_button_wakes_it_in_both_modes() {
    let dir = variant("uno-sleep", "accurate", |d| {
        let p = d.join("project.json");
        let text = std::fs::read_to_string(&p).unwrap();
        let text = text.replace(r#""usb": 0 }"#, r#""usb": 0, "accurate": 1 }"#);
        std::fs::write(&p, text).unwrap();
    });
    let hand = 34.0 + 0.1 * (12.0 + 10.0);
    for r in [run("uno-sleep", "2s"), run_dir(&dir, "2s")] {
        assert_eq!(r["serial"]["uno"], "wake 1\r\nwake 2\r\n");
        assert!(codes(&r).is_empty(), "{:?}", codes(&r));
        let avg = battery_avg_ma(&r);
        assert!((avg / hand - 1.0).abs() < 0.1, "{avg} mA vs {hand} mA");
    }
}

/// MicroPython on the same battery-powered ESP32: `machine.lightsleep(ms)` returns with the
/// program's state intact, `machine.deepsleep(ms)` boots the script afresh.
#[test]
fn micropython_lightsleep_returns_and_deepsleep_reboots() {
    let dir = variant("esp32-deep-sleep", "micropython", |d| {
        let p = d.join("project.json");
        let text = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, text.replace(r#""sketch": 1, "#, "")).unwrap();
        let fw = d.join("firmware/esp32");
        std::fs::remove_file(fw.join("sketch.ino")).unwrap();
        let py = "import machine, time\n\
                  print('boot', time.ticks_ms())\n\
                  for n in range(2):\n    machine.lightsleep(200)\n    print('light', n)\n\
                  machine.deepsleep(500)\n";
        std::fs::write(fw.join("main.py"), py).unwrap();
    });
    let r = run_dir(&dir, "2.5s");
    let serial = r["serial"]["esp32"].as_str().unwrap();
    let boots = serial.matches("boot 0").count();
    assert!(
        boots >= 2 && serial.matches("light 1").count() >= 2,
        "{serial}"
    );
    assert!(
        serial.starts_with("boot 0\nlight 0\nlight 1\nboot 0"),
        "{serial}"
    );
}

/// The LowPower library (fast mode): powerDown for a watchdog period, or until INT0.
#[test]
fn lowpower_naps_for_its_period_or_until_an_interrupt() {
    let dir = variant("uno-sleep", "lowpower", |d| {
        let sketch = "#include <LowPower.h>\n\
            void onPress() {}\n\
            void setup() {\n  pinMode(2, INPUT_PULLUP);\n  Serial.begin(115200);\n  \
            attachInterrupt(digitalPinToInterrupt(2), onPress, FALLING);\n}\n\
            void loop() {\n  LowPower.powerDown(SLEEP_500MS, ADC_OFF, BOD_OFF);\n  \
            Serial.println(millis());\n}\n";
        std::fs::write(d.join("firmware/uno/sketch.ino"), sketch).unwrap();
    });
    // 500 ms naps, cut short by the presses at 300 and 1300 ms.
    let r = run_dir(&dir, "2s");
    assert_eq!(r["serial"]["uno"], "300\r\n800\r\n1300\r\n1800\r\n");
}

/// Two ESP32s on the simulated access point: each joins after 500 ms with a 192.168.4.x
/// address, the sensor's broadcasts reach the display, and the display's unicast acks return.
#[test]
fn wifi_udp_broadcasts_reach_the_display_and_acks_come_back() {
    let r = run("wifi-udp", "1.6s");
    assert_eq!(
        r["serial"]["display"],
        format!(
            "display at 192.168.4.3\r\n{}",
            "2047 from 192.168.4.2\r\n".repeat(5)
        )
    );
    assert_eq!(
        r["serial"]["sensor"],
        "sensor at 192.168.4.2\r\nack 1\r\nack 2\r\nack 3\r\nack 4\r\nack 5\r\n"
    );
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
}

/// MicroPython's network.WLAN + socket talk to the C++ sensor over the same simulated network.
#[test]
fn micropython_sockets_answer_a_cpp_sensor() {
    let dir = variant("wifi-udp", "micropython", |d| {
        edit_file(
            &d.join("project.json"),
            r#""id": "display", "kind": "esp32", "params": { "sketch": 1 }"#,
            r#""id": "display", "kind": "esp32""#,
        );
        let fw = d.join("firmware/display");
        std::fs::remove_file(fw.join("sketch.ino")).unwrap();
        let py = "import network, socket, time\n\
                  w = network.WLAN(network.STA_IF)\nw.active(True)\nw.connect('bench', 'secret')\n\
                  while not w.isconnected():\n    time.sleep_ms(50)\n\
                  print('display at', w.ifconfig()[0])\n\
                  s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)\ns.bind(('0.0.0.0', 4210))\n\
                  for n in range(3):\n    data, addr = s.recvfrom(64)\n    print(data.decode(), addr)\n    \
                  s.sendto(b'ack %d' % (n + 1), addr)\n";
        std::fs::write(fw.join("main.py"), py).unwrap();
    });
    let r = run_dir(&dir, "1.6s");
    assert_eq!(
        r["serial"]["display"],
        format!(
            "display at 192.168.4.3\n{}",
            "2047 ('192.168.4.2', 4211)\n".repeat(3)
        )
    );
    assert_eq!(
        r["serial"]["sensor"],
        "sensor at 192.168.4.2\r\nack 1\r\nack 2\r\nack 3\r\n"
    );
}

/// With `radio_loss` the lost frames come from the project's seed: the same seed loses the
/// same datagrams on every run, a different seed loses others.
#[test]
fn radio_loss_is_seeded_and_repeatable() {
    let lossy = |seed: u64| {
        let dir = variant("wifi-udp", &format!("loss{seed}"), |d| {
            edit_file(
                &d.join("project.json"),
                r#""name": "wifi-udp","#,
                &format!(r#""name": "wifi-udp", "radio_loss": 0.5, "seed": {seed},"#),
            );
        });
        let r = run_dir(&dir, "3s");
        (
            r["serial"]["display"].as_str().unwrap().to_string(),
            r["serial"]["sensor"].as_str().unwrap().to_string(),
        )
    };
    let (a, b, c) = (lossy(7), lossy(7), lossy(8));
    assert_eq!(a, b);
    assert_ne!(a, c);
    // 11 broadcasts in 3 s: each reading and each ack crosses the air once, at 50% loss.
    let readings = a.0.matches(" from ").count();
    assert!((1..11).contains(&readings), "{a:?}");
    assert!(a.1.matches("ack").count() <= readings, "{a:?}");
}

/// ESP-NOW shares the loss model: at `radio_loss` 1 no frame reaches the light.
#[test]
fn espnow_frames_are_lost_at_full_radio_loss() {
    let dir = variant("espnow-remote", "loss", |d| {
        let p = d.join("project.json");
        let text = std::fs::read_to_string(&p).unwrap();
        let text = text.replacen('{', r#"{ "radio_loss": 1.0,"#, 1);
        std::fs::write(&p, text).unwrap();
    });
    let r = run_dir(&dir, "2s");
    assert!(!r["serial"]["light"].as_str().unwrap().contains("got"));
    assert!(!r["serial"]["remote"].as_str().unwrap().contains("reply"));
}

/// Runs `sketch` on an example's Uno in fast and in accurate mode.
fn both_modes(example: &str, sketch: &str, dur: &str) -> (serde_json::Value, serde_json::Value) {
    let write = |d: &Path| std::fs::write(d.join("firmware/uno/sketch.ino"), sketch).unwrap();
    let fast = variant(example, "corpus-fast", write);
    let accurate = variant(example, "corpus-accurate", |d| {
        write(d);
        edit_file(
            &d.join("project.json"),
            r#""kind": "uno","#,
            r#""kind": "uno", "params": { "accurate": 1 },"#,
        );
    });
    (run_dir(&fast, dur), run_dir(&accurate, dur))
}

/// The firmware corpus (ARCHITECTURE.md §10.4): the classic Arduino examples, written here
/// from their published behaviour, agree in both CPU modes (Blink and Button are covered by
/// `examples_match_in_both_modes`). Timing-dependent values within 5% of full scale.
#[test]
fn arduino_corpus_agrees_in_both_modes() {
    // AnalogReadSerial: the pot reading every 100 ms.
    let (f, a) = both_modes(
        "analog",
        "void setup() { Serial.begin(9600); }\n\
         void loop() { Serial.println(analogRead(A0)); delay(100); }\n",
        "1s",
    );
    assert_eq!(f["serial"]["uno"].as_str().unwrap().lines().count(), 10);
    assert_eq!(f["serial"], a["serial"]);

    // Fade: PWM brightness ramps 0..255..0 in steps of 5 every 30 ms (LED behind a transistor).
    let fade = "int b = 0, step = 5;\n\
        void setup() { pinMode(9, OUTPUT); }\n\
        void loop() { analogWrite(9, b); b += step; if (b <= 0 || b >= 255) step = -step; delay(30); }\n";
    for dur in ["0.5s", "1.3s", "2s"] {
        let (f, a) = both_modes("night-light", fade, dur);
        let (f, a) = (
            f["leds_ma"]["led1"].as_f64().unwrap(),
            a["leds_ma"]["led1"].as_f64().unwrap(),
        );
        assert!(
            f > 0.5 && (f - a).abs() < 0.05 * 20.0,
            "{dur}: {f} vs {a} mA"
        );
    }

    // Sweep: the servo steps 1° every 15 ms from 0°, so ~140° at 2.1 s.
    let (f, a) = both_modes(
        "actuators",
        "#include <Servo.h>\nServo s; int pos = 0;\n\
         void setup() { s.attach(9); }\n\
         void loop() { s.write(pos); pos = pos < 180 ? pos + 1 : 0; delay(15); }\n",
        "2.1s",
    );
    let (f, a) = (
        f["actuators"]["arm"]["angle_deg"].as_f64().unwrap(),
        a["actuators"]["arm"]["angle_deg"].as_f64().unwrap(),
    );
    assert!(
        (130.0..=141.0).contains(&f) && (f - a).abs() <= 0.05 * 180.0,
        "{f} vs {a}"
    );

    // Wire scanner: every address that acknowledges.
    let (f, a) = both_modes(
        "i2c-displays",
        "#include <Wire.h>\n\
         void setup() {\n  Serial.begin(9600);\n  Wire.begin();\n  \
         for (int addr = 1; addr < 127; addr++) {\n    Wire.beginTransmission(addr);\n    \
         if (Wire.endTransmission() == 0) { Serial.print(\"found 0x\"); Serial.println(addr, HEX); }\n  }\n  \
         Serial.println(\"done\");\n}\nvoid loop() {}\n",
        "1s",
    );
    assert_eq!(
        f["serial"]["uno"],
        "found 0x27\r\nfound 0x3C\r\nfound 0x48\r\ndone\r\n"
    );
    assert_eq!(f["serial"], a["serial"]);
}

/// FreeRTOS on two cores: pinned tasks stay on their core and run side by side; an unpinned
/// task takes the core that is free; the higher priority wins on each core.
#[test]
fn freertos_tasks_run_on_both_cores() {
    let dir = variant("esp32-freertos", "cores", |d| {
        std::fs::write(
            d.join("firmware/esp32/sketch.ino"),
            "SemaphoreHandle_t lock;\n\
             void say(const char* who) {\n  xSemaphoreTake(lock, portMAX_DELAY);\n  \
             Serial.print(who); Serial.print(\" core \"); Serial.print(xPortGetCoreID());\n  \
             Serial.print(\" at \"); Serial.println(millis());\n  xSemaphoreGive(lock);\n}\n\
             void spin(void* who) {\n  unsigned long t0 = millis();\n  while (millis() - t0 < 100) {}\n  \
             say((const char*)who);\n  vTaskDelete(nullptr);\n}\n\
             void setup() {\n  Serial.begin(115200);\n  lock = xSemaphoreCreateMutex();\n  \
             xTaskCreatePinnedToCore(spin, \"a\", 2048, (void*)\"a\", 1, nullptr, 0);\n  \
             xTaskCreatePinnedToCore(spin, \"b\", 2048, (void*)\"b\", 2, nullptr, 1);\n  \
             xTaskCreate(spin, \"c\", 2048, (void*)\"c\", 3, nullptr);\n}\n\
             void loop() { say(\"loop\"); delay(1000); }\n",
        )
        .unwrap();
        std::fs::write(d.join("stimuli/default.json"), "[]").unwrap();
    });
    let r = run_dir(&dir, "350ms");
    // Creating b (priority 2) preempts setup() (priority 1) on core 1, so a and b spin side by
    // side; setup then creates c (unpinned, highest): both cores are free and the tie goes to
    // core 1; loop() last. On one core the ends would be 100/200/300/300.
    assert_eq!(
        r["serial"]["esp32"],
        "b core 1 at 100\r\na core 0 at 100\r\nc core 1 at 200\r\nloop core 1 at 200\r\n"
    );
}

/// A sketch that needs a library the clean-room AVR core lacks is rebuilt with arduino-cli
/// (`LT_ARDUINO_CLI`): here a stand-in that checks the call and returns `uno-accurate`'s HEX.
#[cfg(unix)]
#[test]
fn accurate_builds_fall_back_to_arduino_cli() {
    use std::os::unix::fs::PermissionsExt;
    let dir = variant("uno-accurate", "arduino-cli", |d| {
        let fw = d.join("firmware/uno");
        std::fs::remove_file(fw.join("firmware.hex")).unwrap();
        std::fs::write(
            fw.join("sketch.ino"),
            "#include <SomeVendorLibrary.h>\nvoid setup() {}\nvoid loop() {}\n",
        )
        .unwrap();
        edit_file(
            &d.join("project.json"),
            r#""kind": "uno","#,
            r#""kind": "uno", "params": { "accurate": 1 },"#,
        );
    });
    let hex = examples().join("uno-accurate/firmware/uno/firmware.hex");
    let cli = dir.join("fake-arduino-cli");
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\n\
             [ \"$1 $2 $3 $4\" = \"compile --fqbn arduino:avr:uno --output-dir\" ] || exit 2\n\
             grep -q SomeVendorLibrary \"$6/sketch.ino\" || exit 3\n\
             mkdir -p \"$5\" && cp {} \"$5/sketch.ino.hex\"\n",
            hex.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "300ms", "--json"])
        .env("LT_ARDUINO_CLI", &cli)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        (r["serial"]["uno"].as_str().unwrap()).starts_with("accurate mode, ATmega328P"),
        "{r}"
    );
    // Without arduino-cli the clean-room error says how to get the library.
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", dir.to_str().unwrap(), "--for", "300ms"])
        .env("LT_ARDUINO_CLI", dir.join("missing"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("SomeVendorLibrary.h"),
        "{err}"
    );
}

#[test]
fn lt_cad_writes_the_sketches_as_dxf() {
    let part = examples().join("../tests/cad-corpus/29-island-in-hole.json");
    let out = std::env::temp_dir().join(format!("lt-island-{}.dxf", std::process::id()));
    // Written from the sketches before any solid is built, so it works without OpenCascade.
    Command::new(env!("CARGO_BIN_EXE_lt"))
        .args([
            "cad",
            part.to_str().unwrap(),
            "--dxf",
            out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let dxf = std::fs::read_to_string(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    // A 40 × 30 rectangle, the hole (r 8) and the island in it (r 3), all on layer s1.
    assert_eq!(dxf.matches("\nLINE\n8\ns1\n").count(), 4, "{dxf}");
    assert_eq!(dxf.matches("\nCIRCLE\n8\ns1\n").count(), 2, "{dxf}");
    assert!(dxf.contains("\n10\n20\n20\n15\n30\n0\n40\n8\n"), "{dxf}");
    assert!(dxf.ends_with("0\nENDSEC\n0\nEOF\n"));
}

#[test]
fn lt_cad_reads_an_assemblys_timeline_files() {
    if !occt_bridge::available() {
        return;
    }
    let asm = examples().join("../tests/cad-assembly/bracket.json");
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["cad", asm.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for line in [
        "base/pad: 12000.000 mm³",
        "post-a/pad: 3000.000 mm³",
        "beam/pad: 3000.000 mm³",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

#[test]
fn lt_cad_writes_an_assembly_as_a_bench() {
    if !occt_bridge::available() {
        return;
    }
    let asm = examples().join("../tests/cad-assembly/hinge.json");
    let out = std::env::temp_dir().join(format!("lt-hinge-{}.json", std::process::id()));
    let status = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args([
            "cad",
            asm.to_str().unwrap(),
            "--mech",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let mech: physics::Mech =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    std::fs::remove_file(&out).unwrap();
    let ids: Vec<&str> = mech.bodies.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["base", "lid"]);
    assert_eq!(mech.joints[0].id, "hinge");
}
