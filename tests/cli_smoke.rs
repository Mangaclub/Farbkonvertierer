//! End-to-End-Smoke-Test der CLI (Binary + Beispielbild + TIFF + JSON-Analyse).

use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_farbkonvertierer")
}

#[test]
fn cli_converts_tiff_with_sliders_and_reports_json() {
    let dir = std::env::temp_dir().join(format!("farbkonvertierer-cli-it-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("out.tif");

    let convert = Command::new(bin())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "convert",
            "assets/sample.png",
            "-o",
            out.to_str().unwrap(),
            "--bits",
            "8",
            "--blue-hue",
            "6",
            "--blue-chroma",
            "10",
        ])
        .output()
        .expect("CLI convert konnte nicht gestartet werden");
    assert!(
        convert.status.success(),
        "convert fehlgeschlagen:\n{}\n{}",
        String::from_utf8_lossy(&convert.stdout),
        String::from_utf8_lossy(&convert.stderr)
    );
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[0..2], b"II", "TIFF-Header fehlt");
    assert!(bytes.len() > 100_000, "TIFF ist unerwartet klein");
    let stdout = String::from_utf8_lossy(&convert.stdout);
    assert!(stdout.contains("PSO Coated v3"));
    assert!(stdout.contains("blue:h+6°"));

    let analyze = Command::new(bin())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "analyze",
            "assets/sample.png",
            "--json",
            "--samples",
            "2000",
        ])
        .output()
        .expect("CLI analyze konnte nicht gestartet werden");
    assert!(
        analyze.status.success(),
        "analyze fehlgeschlagen: {}",
        String::from_utf8_lossy(&analyze.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&analyze.stdout).unwrap();
    let samples = report["stats"]["samples"].as_u64().unwrap_or(0);
    assert!(samples > 0 && samples <= 3000, "samples={samples}");
    assert!(report["stats"]["max_tac_pct"].as_f64().unwrap() <= 300.5);
    assert!(report["stats"]["mean_de2000"].as_f64().unwrap() < 5.0);

    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_dir(&dir);
}
