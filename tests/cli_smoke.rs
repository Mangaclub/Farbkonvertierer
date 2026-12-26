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

#[test]
fn cli_exports_print_ready_pdfx_with_report() {
    let dir = std::env::temp_dir().join(format!("farbkonvertierer-cli-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("print.pdf");
    let report_path = dir.join("report.json");
    let result = Command::new(bin())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "convert",
            "assets/sample.png",
            "-o",
            out.to_str().unwrap(),
            "--format",
            "pdf",
            "--pdf-standard",
            "pdfx-1a-2003",
            "--dpi",
            "72",
            "--bleed-mm",
            "2",
            "--pdf-title",
            "Print job",
            "--report",
            report_path.to_str().unwrap(),
            "--samples",
            "256",
        ])
        .output()
        .expect("PDF-CLI konnte nicht gestartet werden");
    assert!(
        result.status.success(),
        "PDF-Export fehlgeschlagen:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.4\n"));
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/GTS_PDFXVersion (PDF/X-1:2003)"));
    assert!(text.contains("/GTS_PDFXConformance (PDF/X-1a:2003)"));
    assert!(text.contains("/OutputConditionIdentifier (FOGRA51)"));
    assert!(text.contains("/BleedBox"));
    assert!(text.contains("/ColorSpace /DeviceCMYK"));
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
    assert_eq!(report["pdf"]["standard"], "PDF/X-1a:2003");
    assert_eq!(report["pdf"]["page"]["trim_px"][0], 1800);
    assert_eq!(report["pdf"]["page"]["trim_px"][1], 1125);
    assert!(report["pdf"]["page"]["bleed_px"].as_u64().unwrap() > 0);
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("PDF:         PDF/X-1a:2003"));
    assert!(stdout.contains("Trim:"));
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&report_path);
    let _ = std::fs::remove_dir(&dir);
}
