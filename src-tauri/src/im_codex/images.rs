//! Bounded preparation of WeCom images and document attachments for one turn.

use crate::{wecom_media, wecom_proto::MediaRef};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageError, ImageFormat, ImageReader, Limits};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::AppHandle;
use tokio::{
    sync::Semaphore,
    task::{spawn_blocking, JoinSet},
    time::timeout,
};

const MAX_IMAGES: usize = 3;
const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;
const DOCUMENT_CHARS: usize = 12_000;
// Leave room for text after base64 expansion in the 4 MiB RPC frame.
const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024 / 2;
const MAX_IMAGE_EDGE: u32 = 8192;
const MAX_IMAGE_PIXELS: u64 = 12_000_000;
const TOO_MANY: &str = "一次最多发送 3 个附件，请分开发送。";
const TOO_LARGE: &str = "本轮图片合计超过 2.5 MiB，请压缩或裁剪后重新发送。";
const BAD_FORMAT: &str = "只支持 PNG、JPEG 或 WebP 图片，请转换格式后重发。";
const BAD_IMAGE: &str = "图片无法解码，请重新截图发送，或粘贴报错文字。";
const DIMENSIONS: &str = "图片分辨率过高，请裁剪或缩小后重新发送。";
const FILE: &str = "附件暂不支持该格式或含敏感内容。请发送普通文本、PDF、DOCX、XLSX，或粘贴相关内容。";
const FETCH_FAILED: &str = "未能取得本轮的全部附件，请重新发送，或粘贴相关内容。";
pub(crate) const IMAGE_QUESTION: &str =
    "请查看本轮图片，说明其中可辨认的内容。如有报错，请解释可能原因。";

pub(crate) struct Image {
    mime: &'static str,
    bytes: Vec<u8>,
}

impl Image {
    pub(super) fn validated(bytes: Vec<u8>) -> Result<Self, String> {
        let (format, mime) = match wecom_media::sniff_media_type(&bytes) {
            Some("image/png") => (ImageFormat::Png, "image/png"),
            Some("image/jpeg") => (ImageFormat::Jpeg, "image/jpeg"),
            Some("image/webp") => (ImageFormat::WebP, "image/webp"),
            _ => return Err(BAD_FORMAT.into()),
        };
        let (width, height) = image_reader(&bytes, format)
            .into_dimensions()
            .map_err(image_error)?;
        if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
            return Err(DIMENSIONS.into());
        }
        // The CLI can silently substitute a text placeholder for an undecodable image.
        // Verify the pixel data and send the original compressed bytes.
        image_reader(&bytes, format).decode().map_err(image_error)?;
        Ok(Self { mime, bytes })
    }

    pub(super) fn into_input(self) -> Value {
        let encoded = STANDARD.encode(self.bytes);
        json!({"type":"image","url":format!("data:{};base64,{encoded}", self.mime)})
    }
}

fn image_reader(bytes: &[u8], format: ImageFormat) -> ImageReader<Cursor<&[u8]>> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader
}

fn image_error(error: ImageError) -> String {
    match error {
        ImageError::Limits(_) => DIMENSIONS,
        _ => BAD_IMAGE,
    }
    .into()
}

fn check_attachments(media: &[MediaRef]) -> Result<(), String> {
    if media.iter().any(|entry| entry.kind != "image" && entry.kind != "file") {
        return Err(FILE.into());
    }
    if media.len() > MAX_IMAGES {
        return Err(TOO_MANY.into());
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct PreparedMedia {
    pub images: Vec<Image>,
    pub documents: Vec<Value>,
}

struct TempDocument(PathBuf);

impl Drop for TempDocument {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn extract_document(bytes: Vec<u8>, name: Option<&str>) -> Result<Value, String> {
    use std::io::Write;
    let name = name.unwrap_or("attachment.txt");
    let path = Path::new(name);
    if path.file_name().and_then(|s| s.to_str()) != Some(name)
        || !crate::im_codex_files::safe_components(path)
        || name.len() > 256
        || bytes.len() > MAX_DOCUMENT_BYTES
    {
        return Err(FILE.into());
    }
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    let text = match ext.as_str() {
        "txt" | "md" | "markdown" | "csv" | "tsv" | "json" | "xml" | "log" | "yaml" | "yml" => {
            if bytes.contains(&0) {
                return Err(FILE.into());
            }
            String::from_utf8(bytes).map_err(|_| "文本附件不是 UTF-8 编码，请转换后重发。")?
        }
        "pdf" | "docx" | "xlsx" => {
            // Bound the expanded Office archive before passing it to the
            // shared document parser. Never use the sender's name as a path.
            if ext != "pdf" {
                let archive = zip::ZipArchive::new(Cursor::new(&bytes)).map_err(|_| FILE)?;
                let total = archive.file_names().count();
                if total > 2048 {
                    return Err(FILE.into());
                }
                let mut archive = archive;
                let mut expanded = 0u64;
                for index in 0..archive.len() {
                    expanded = expanded.saturating_add(archive.by_index(index).map_err(|_| FILE)?.size());
                    if expanded > 48 * 1024 * 1024 {
                        return Err(FILE.into());
                    }
                }
            }
            let temporary = std::env::temp_dir().join(format!("aw-im-codex-{:032x}.{ext}", rand::random::<u128>()));
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary).map_err(|_| "无法准备文档附件")?;
            let cleanup = TempDocument(temporary);
            file.write_all(&bytes).map_err(|_| "无法准备文档附件")?;
            drop(file);
            crate::agent_docs::read_document(&cleanup.0, DOCUMENT_CHARS + 1)
                .map_err(|_| "无法提取附件文字层，请检查文件格式。扫描件请发送截图。")?
        }
        _ => return Err(FILE.into()),
    };
    if text.contains("PRIVATE KEY-----") || text.trim().is_empty() {
        return Err(FILE.into());
    }
    let text = crate::wecom_sanitize::redact_credentials(&text);
    let clipped = text.chars().count() > DOCUMENT_CHARS;
    Ok(json!({"name":name,"text":text.chars().take(DOCUMENT_CHARS).collect::<String>(),"truncated":clipped}))
}

fn charge_image_bytes(remaining: usize, received: usize) -> Result<usize, String> {
    remaining
        .checked_sub(received)
        .ok_or_else(|| TOO_LARGE.into())
}

pub(crate) enum Prefetch {
    Ready(Result<PreparedMedia, String>),
    Running(JoinSet<Result<PreparedMedia, String>>),
}

impl Prefetch {
    pub(crate) fn start(app: &AppHandle, bot_id: &str, media: &[MediaRef]) -> Self {
        if let Err(error) = check_attachments(media) {
            return Self::Ready(Err(error));
        }
        if media.is_empty() {
            return Self::Ready(Ok(PreparedMedia::default()));
        }

        let (app, bot_id, media) = (app.clone(), bot_id.to_owned(), media.to_vec());
        // Start before the session lock to use short-lived links promptly.
        // Dropping the JoinSet aborts an unfinished download.
        let mut task = JoinSet::new();
        task.spawn(async move {
            static DOWNLOADS: Semaphore = Semaphore::const_new(8);
            timeout(Duration::from_secs(60), async {
                // Keep a global cap on in-flight downloads across the IM bots.
                let mut permit = DOWNLOADS.acquire().await.map_err(|_| FETCH_FAILED)?;
                let mut prepared = PreparedMedia::default();
                let mut remaining = MAX_IMAGE_BYTES;
                let mut document_remaining = MAX_DOCUMENT_BYTES;
                for entry in &media {
                    let (bytes, _) = wecom_media::fetch_inbound_bytes(&app, &bot_id, entry)
                        .await
                        .map_err(|error| {
                            if error.contains("媒体超过") {
                                TOO_LARGE
                            } else {
                                FETCH_FAILED
                            }
                        })?;
                    if entry.kind == "image" {
                        remaining = charge_image_bytes(remaining, bytes.len())?;
                        let (decoded, returned) = spawn_blocking(move || (Image::validated(bytes), permit))
                            .await
                            .map_err(|_| FETCH_FAILED)?;
                        permit = returned;
                        prepared.images.push(decoded?);
                    } else {
                        document_remaining = document_remaining.checked_sub(bytes.len()).ok_or("本轮文件附件合计超过 10 MiB，请分开发送。")?;
                        let name = entry.filename.clone();
                        let (document, returned) = spawn_blocking(move || (extract_document(bytes, name.as_deref()), permit))
                            .await.map_err(|_| FETCH_FAILED)?;
                        permit = returned;
                        prepared.documents.push(document?);
                    }
                }
                Ok(prepared)
            })
            .await
            .map_err(|_| FETCH_FAILED)?
        });
        Self::Running(task)
    }

    pub(crate) async fn collect(self) -> Result<PreparedMedia, String> {
        match self {
            Self::Ready(result) => result,
            Self::Running(mut task) => match task.join_next().await {
                Some(Ok(result)) => result,
                _ => Err(FETCH_FAILED.into()),
            },
        }
    }
}

#[cfg(test)]
pub(super) fn fixture_image(format: ImageFormat) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(32, 32)
        .write_to(&mut buffer, format)
        .unwrap();
    buffer.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_HEADER: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10];

    fn attachment(kind: &str) -> MediaRef {
        MediaRef {
            kind: kind.into(),
            protocol: String::new(),
            url: "https://example.invalid/temporary-url".into(),
            media_id: None,
            filename: Some("ignored.png".into()),
            aeskey: None,
        }
    }

    #[test]
    fn accepts_files_and_rejects_excess_count_before_download() {
        assert_eq!(
            check_attachments(&[attachment("image"), attachment("audio")]).unwrap_err(),
            FILE
        );
        assert!(check_attachments(&[attachment("image"), attachment("file")]).is_ok());
        assert_eq!(
            check_attachments(&vec![attachment("image"); 4]).unwrap_err(),
            TOO_MANY
        );
        assert!(check_attachments(&vec![attachment("image"); 3]).is_ok());
    }

    #[test]
    fn document_attachment_is_bounded_and_cannot_supply_a_path() {
        let extracted = extract_document(b"sample report\nsecond line".to_vec(), Some("report.md")).unwrap();
        assert_eq!(extracted["text"], "sample report\nsecond line");
        assert!(extract_document(b"text".to_vec(), Some("../report.md")).is_err());
        assert!(extract_document(b"text".to_vec(), Some("secrets.json")).is_err());
        assert!(extract_document(b"\0\x01".to_vec(), Some("report.txt")).is_err());
        assert!(extract_document(vec![b'x'; DOCUMENT_CHARS + 1], Some("report.txt")).unwrap()["truncated"] == true);
    }

    fn office_fixture(entries: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn docx_and_xlsx_attachments_use_the_document_text_layer() {
        let docx = office_fixture(&[("word/document.xml", "<w:body><w:p><w:r><w:t>DOCX_FIXTURE</w:t></w:r></w:p></w:body>")]);
        assert!(extract_document(docx, Some("report.docx")).unwrap()["text"].as_str().unwrap().contains("DOCX_FIXTURE"));
        let xlsx = office_fixture(&[
            ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:A2"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>name</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>XLSX_FIXTURE</t></is></c></row></sheetData></worksheet>"#),
        ]);
        assert!(extract_document(xlsx, Some("report.xlsx")).unwrap()["text"].as_str().unwrap().contains("XLSX_FIXTURE"));
    }

    #[test]
    fn pdf_attachment_uses_text_layer() {
        use lopdf::{dictionary, content::{Content, Operation}, Document, Object, Stream};
        let mut pdf = Document::with_version("1.5");
        let pages = pdf.new_object_id();
        let font = pdf.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding"});
        let content = Content { operations: vec![Operation::new("BT", vec![]), Operation::new("Tf", vec!["F1".into(), 12.into()]), Operation::new("Td", vec![20.into(), 40.into()]), Operation::new("Tj", vec![Object::string_literal("PDF_FIXTURE")]), Operation::new("ET", vec![])] };
        let content = pdf.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page = pdf.add_object(dictionary! {"Type"=>"Page", "Parent"=>pages, "Contents"=>content, "Resources"=>dictionary! {"Font"=>dictionary! {"F1"=>font}}});
        pdf.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages", "Kids"=>vec![page.into()], "Count"=>1, "MediaBox"=>vec![0.into(),0.into(),200.into(),200.into()]}));
        let catalog = pdf.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>pages});
        pdf.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).unwrap();
        assert!(extract_document(bytes, Some("fixture.pdf")).unwrap()["text"].as_str().unwrap().contains("PDF_FIXTURE"));
    }

    #[test]
    fn verifies_image_data_and_accepts_supported_formats() {
        for (format, expected) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::WebP, "image/webp"),
        ] {
            assert_eq!(
                Image::validated(fixture_image(format)).unwrap().mime,
                expected
            );
        }
        assert!(matches!(Image::validated(PNG_HEADER.to_vec()), Err(error) if error == BAD_IMAGE));
        assert!(matches!(Image::validated(b"%PDF-".to_vec()), Err(error) if error == BAD_FORMAT));
    }

    #[test]
    fn limits_combined_source_bytes_and_decoded_dimensions() {
        let remaining = charge_image_bytes(MAX_IMAGE_BYTES, MAX_IMAGE_BYTES - 1).unwrap();
        assert_eq!(charge_image_bytes(remaining, 1).unwrap(), 0);
        assert_eq!(charge_image_bytes(remaining, 2).unwrap_err(), TOO_LARGE);

        let mut oversized = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(MAX_IMAGE_EDGE + 1, 1)
            .write_to(&mut oversized, ImageFormat::Png)
            .unwrap();
        assert!(
            matches!(Image::validated(oversized.into_inner()), Err(error) if error == DIMENSIONS)
        );
    }
}
