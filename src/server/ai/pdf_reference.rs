//! Local PDF reference preview. No document is sent to any model by this route.
//! Text and PNGs are extracted from a capped number of pages in a temporary
//! directory, with no shell, process timeout and bounded output.
use super::{ai_chat, ApiError, ApiResult};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore, time::timeout};

pub const PDF_BYTES: usize = 8 * 1024 * 1024;
const MAX_PAGES: usize = 5;
const MAX_IMAGES: usize = 2;
const TEXT_BYTES: usize = 64 * 1024;
const TEXT_CHARS: usize = 12_000;
const PNG_BYTES: u64 = 2 * 1024 * 1024;
static SLOTS: Semaphore = Semaphore::const_new(2);

fn error(status: StatusCode, text: &'static str) -> ApiError {
    ApiError(status, text.into())
}
fn pdf_valid(bytes: &[u8]) -> bool {
    bytes.len() <= PDF_BYTES && bytes.len() > 16 && bytes.starts_with(b"%PDF-")
}

async fn process(
    program: &str,
    args: &[std::ffi::OsString],
    dir: &Path,
    cap: usize,
) -> ApiResult<Vec<u8>> {
    process_with_timeout(program, args, dir, cap, Duration::from_secs(8)).await
}
async fn process_with_timeout(
    program: &str,
    args: &[std::ffi::OsString],
    dir: &Path,
    cap: usize,
    limit: Duration,
) -> ApiResult<Vec<u8>> {
    let mut command = Command::new(program);
    command
        .args(args)
        // Uploaded PDFs are untrusted. Do not expose server credentials (AI
        // keys, DB DSNs, proxy secrets) in the native parser environment.
        // This is defense in depth, not an operating-system sandbox.
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "local PDF tools unavailable (install poppler-utils)",
        )
    })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| error(StatusCode::INTERNAL_SERVER_ERROR, "PDF processing failed"))?;
    let output = timeout(limit, async {
        let mut bytes = Vec::new();
        let mut part = [0u8; 4096];
        loop {
            let n = stdout
                .read(&mut part)
                .await
                .map_err(|_| error(StatusCode::UNPROCESSABLE_ENTITY, "PDF extraction failed"))?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > cap {
                return Err(error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "PDF extracted content exceeds limit",
                ));
            }
            bytes.extend_from_slice(&part[..n]);
        }
        let status = child
            .wait()
            .await
            .map_err(|_| error(StatusCode::UNPROCESSABLE_ENTITY, "PDF processing failed"))?;
        if !status.success() {
            return Err(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid, encrypted or unsupported PDF",
            ));
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| error(StatusCode::GATEWAY_TIMEOUT, "PDF processing timed out"))??;
    Ok(output)
}
fn arg(v: impl ToString) -> std::ffi::OsString {
    v.to_string().into()
}
fn pages(info: &str) -> ApiResult<usize> {
    if info.lines().any(|l| {
        l.starts_with("Encrypted:")
            && !l
                .split_whitespace()
                .nth(1)
                .is_some_and(|v| v.eq_ignore_ascii_case("no"))
    }) {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "encrypted PDFs are not supported",
        ));
    }
    info.lines()
        .find_map(|line| {
            line.strip_prefix("Pages:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .filter(|n| *n > 0 && *n <= 100_000)
        .ok_or_else(|| error(StatusCode::UNPROCESSABLE_ENTITY, "invalid PDF page count"))
}
async fn preview(bytes: &[u8]) -> ApiResult<Value> {
    if !pdf_valid(bytes) {
        return Err(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "file must be a PDF up to 8 MiB",
        ));
    }
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "PDF preview busy"))?;
    let dir = tempfile::tempdir().map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PDF temporary storage unavailable",
        )
    })?;
    let path = dir.path().join("reference.pdf");
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "PDF storage failed"))?;
    let file = path.as_os_str().to_owned();
    let info = process("pdfinfo", &[file.clone()], dir.path(), 32 * 1024).await?;
    let count = pages(&String::from_utf8_lossy(&info))?;
    let extracted = count.min(MAX_PAGES);
    let text = process(
        "pdftotext",
        &[
            arg("-f"),
            arg(1),
            arg("-l"),
            arg(extracted),
            arg("-layout"),
            arg("-nopgbrk"),
            file.clone(),
            arg("-"),
        ],
        dir.path(),
        TEXT_BYTES,
    )
    .await?;
    let decoded = String::from_utf8_lossy(&text);
    let sanitized: String = decoded
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect();
    let text_truncated = sanitized.chars().count() > TEXT_CHARS;
    let text: String = sanitized.chars().take(TEXT_CHARS).collect();
    let prefix = dir.path().join("page");
    let image_count = extracted.min(MAX_IMAGES);
    let mut previews = Vec::new();
    let mut image_warning = false;
    // Rendering is strictly bounded by two pages and 1024 pixels/page.
    // Failure to render an image needn't discard useful extracted text.
    let rendered = process(
        "pdftoppm",
        &[
            arg("-f"),
            arg(1),
            arg("-l"),
            arg(image_count),
            arg("-scale-to"),
            arg(1024),
            arg("-png"),
            file,
            prefix.as_os_str().to_owned(),
        ],
        dir.path(),
        8 * 1024,
    )
    .await;
    if rendered.is_ok() {
        let mut entries = tokio::fs::read_dir(dir.path())
            .await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "PDF preview unavailable"))?;
        let mut files = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "PDF preview unavailable"))?
        {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("page-") && name.ends_with(".png") {
                files.push((name, entry.path()));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, path) in files.into_iter().take(image_count) {
            let page = name
                .trim_start_matches("page-")
                .trim_end_matches(".png")
                .parse::<usize>()
                .ok();
            let Some(page) = page.filter(|p| *p > 0 && *p <= image_count) else {
                continue;
            };
            let Ok(meta) = tokio::fs::metadata(&path).await else {
                image_warning = true;
                continue;
            };
            if meta.len() > PNG_BYTES {
                image_warning = true;
                continue;
            }
            let Ok(bytes) = tokio::fs::read(&path).await else {
                image_warning = true;
                continue;
            };
            if bytes.len() < 24
                || bytes.len() as u64 > PNG_BYTES
                || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            {
                image_warning = true;
                continue;
            }
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            if width == 0 || height == 0 || width > 1024 || height > 1024 {
                image_warning = true;
                continue;
            }
            previews.push(json!({"page":page,"width":width,"height":height,
                "data_url":format!("data:image/png;base64,{}",STANDARD.encode(bytes))}));
        }
        if previews.len() != image_count {
            image_warning = true
        }
    } else {
        image_warning = true
    }
    Ok(
        json!({"pages":count,"extracted_pages":extracted,"text":text,"text_truncated":text_truncated,
        "pages_truncated":count>extracted,"images":previews,"image_warning":image_warning,
        "local_only":true,"sent_to_model":false,"vision_supported":ai_chat::vision_configured()}),
    )
}
pub async fn parse_pdf(headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    if !ai_chat::same_origin(&headers) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "cross-site PDF uploads are not allowed",
        ));
    }
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim())
        != Some("application/pdf")
    {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "expected application/pdf",
        ));
    }
    Ok(Json(preview(&body).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_pdf() -> Vec<u8> {
        let stream = "BT /F1 14 Tf 50 100 Td (Forest style reference) Tj ET\n";
        let objects=vec![
          "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
          "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
          "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 180] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
          "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
          format!("<< /Length {} >>\nstream\n{}endstream",stream.len(),stream),
        ];
        let mut data = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, obj) in objects.iter().enumerate() {
            offsets.push(data.len());
            data.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, obj).as_bytes());
        }
        let xref = data.len();
        data.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            data.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        data.extend_from_slice(
            format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        data
    }
    #[test]
    fn pdf_magic_limits_and_encryption() {
        assert!(!pdf_valid(b"not PDF"));
        assert!(pdf_valid(&test_pdf()));
        assert!(pages("Pages: 12\nEncrypted: no\n").is_ok());
        assert!(pages("Pages: 1\nEncrypted: yes\n").is_err());
    }
    #[tokio::test]
    async fn parser_environment_does_not_inherit_server_variables() {
        let dir = tempfile::tempdir().unwrap();
        let data = process("env", &[], dir.path(), 8 * 1024)
            .await
            .unwrap_or_else(|_| panic!("env fixture"));
        let text = String::from_utf8_lossy(&data);
        let mut keys: Vec<_> = text
            .lines()
            .filter_map(|line| line.split_once('=').map(|(key, _)| key))
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["HOME", "LC_ALL", "PATH", "TMPDIR"]);
    }
    #[tokio::test]
    async fn process_output_cap_and_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let capped = process_with_timeout(
            "printf",
            &[arg("abcdef")],
            dir.path(),
            3,
            Duration::from_secs(1),
        )
        .await;
        assert!(matches!(capped,Err(e) if e.0==StatusCode::PAYLOAD_TOO_LARGE));
        let stopped = process_with_timeout(
            "sleep",
            &[arg(1)],
            dir.path(),
            32,
            Duration::from_millis(30),
        )
        .await;
        assert!(matches!(stopped,Err(e) if e.0==StatusCode::GATEWAY_TIMEOUT));
        let mut oversized = vec![0u8; PDF_BYTES + 1];
        oversized[..5].copy_from_slice(b"%PDF-");
        assert!(!pdf_valid(&oversized));
    }
    #[tokio::test]
    async fn real_poppler_local_fixture() {
        if std::process::Command::new("pdfinfo")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("poppler not installed; skipped");
            return;
        }
        let data = preview(&test_pdf())
            .await
            .unwrap_or_else(|_| panic!("valid Poppler fixture failed"));
        assert_eq!(data["pages"], 1);
        assert!(data["text"]
            .as_str()
            .unwrap()
            .contains("Forest style reference"));
        assert_eq!(data["sent_to_model"], false);
        if std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_ok()
        {
            let images = data["images"].as_array().unwrap();
            assert_eq!(images.len(), 1);
            assert!(images[0]["data_url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,"));
        }
        assert!(preview(b"%PDF-1.4\ncorrupt invalid content").await.is_err());
    }
}
