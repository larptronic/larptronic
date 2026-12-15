//! M0 acceptance: example projects run headless with the expected behavior and diagnostics.

use std::process::Command;

fn run(example: &str, dur: &str) -> serde_json::Value {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/");
    let out = Command::new(env!("CARGO_BIN_EXE_lt"))
        .args(["run", &format!("{dir}{example}"), "--for", dur, "--json"])
        .output()
        .expect("lt runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json report")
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
