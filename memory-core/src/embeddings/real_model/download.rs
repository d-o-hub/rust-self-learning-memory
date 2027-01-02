//! Stream model artifacts into private siblings and publish only usable files.

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use std::path::Path;
use tempfile::TempPath;

/// Only transport failures are retried. A bad cache entry or backend failure
/// must not trigger repeated downloads or overwrite a manual installation.
pub(super) async fn load_artifact<T: Send + 'static>(
    base_url: &str,
    path: &Path,
    load: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    let filename = path
        .file_name()
        .context("Missing artifact name")?
        .to_string_lossy();
    let staged = if tokio::fs::try_exists(path).await? {
        None
    } else {
        let url = format!("{base_url}/{filename}");
        Some(
            download_file_with_progress(&url, path)
                .await
                .with_context(|| format!("Failed to download {url} for {}", path.display()))?,
        )
    };

    let target = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let source = staged.as_deref().unwrap_or(&target);
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let value = validate_downloaded_file(source, &name)
            .and_then(|()| load(source))
            .with_context(|| {
                format!(
                    "Cannot load {}. Check the backend or replace this artifact",
                    target.display()
                )
            })?;
        if let Some(temp) = staged {
            // Same-directory atomic replacement on Unix and Windows. On failure
            // only this attempt's TempPath is removed, never the destination.
            // Drop the returned TempPath now, so the staged file is removed
            // before the error reaches the caller.
            temp.persist(&target)
                .map_err(|failed| failed.error)
                .with_context(|| format!("Cannot publish {}", target.display()))?;
        }
        Ok(value)
    })
    .await?
}

async fn download_file_with_progress(url: &str, path: &Path) -> Result<TempPath> {
    for delay_ms in [200, 400] {
        match attempt_download(url, path).await {
            Ok(temp) => return Ok(temp),
            Err(error) => {
                tracing::warn!(%error, delay_ms, "Retrying model download");
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
        }
    }
    attempt_download(url, path).await
}

async fn attempt_download(url: &str, path: &Path) -> Result<TempPath> {
    use futures::StreamExt;
    use std::time::Duration;
    use tokio::io::{AsyncWriteExt, BufWriter};

    let client = Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .context("Failed to build HTTP client")?;

    let response = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Failed to fetch URL: {url}"))?;

    if response.status() != reqwest::StatusCode::OK {
        return Err(anyhow::anyhow!(
            "HTTP error downloading {url}: {}",
            response.status()
        ));
    }

    let expected = response.content_length();
    let total_size = expected.unwrap_or(0);
    let mut downloaded = 0u64;
    let mut stream = response.bytes_stream();

    let parent = path.parent().context("Missing cache directory")?.to_owned();
    tokio::fs::create_dir_all(&parent).await?;
    let (file, temp) = tokio::task::spawn_blocking(move || {
        tempfile::Builder::new()
            .prefix(".download-")
            .tempfile_in(parent)
    })
    .await??
    .into_parts();
    let mut writer = BufWriter::new(tokio::fs::File::from_std(file));
    let start_time = std::time::Instant::now();

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.with_context(|| "Failed to read download chunk")?;
        writer
            .write_all(&chunk)
            .await
            .context("Failed to write to file")?;
        downloaded += chunk.len() as u64;

        // Log progress every 1MB or every 5 seconds
        if total_size > 0 && (downloaded % 1_048_576 == 0 || start_time.elapsed().as_secs() >= 5) {
            let progress = (downloaded as f64 / total_size as f64) * 100.0;
            let elapsed = start_time.elapsed();
            let speed = if elapsed.as_secs() > 0 {
                (downloaded as f64 / 1_048_576.0) / elapsed.as_secs_f64()
            } else {
                0.0
            };

            tracing::info!(
                "Progress: {:.1}% ({:.2}/{:.2} MB, {:.2} MB/s)",
                progress,
                downloaded as f64 / 1_048_576.0,
                total_size as f64 / 1_048_576.0,
                speed
            );
        }
    }

    writer.flush().await.context("Failed to flush file")?;

    drop(writer);
    ensure!(downloaded > 0, "Empty response for {url}");
    if let Some(length) = expected {
        ensure!(
            downloaded == length,
            "Expected {length} bytes from {url}, received {downloaded}"
        );
    }
    Ok(temp)
}

/// Validate that a downloaded file exists and is readable
#[cfg(all(feature = "local-embeddings", feature = "reqwest"))]
pub fn validate_downloaded_file(path: &std::path::Path, filename: &str) -> anyhow::Result<()> {
    use std::io::Read;
    if !path.exists() {
        return Err(anyhow::anyhow!(
            "Downloaded file not found: {}",
            path.display()
        ));
    }

    let metadata = std::fs::metadata(path)
        .with_context(|| format!("Failed to read metadata for file: {}", path.display()))?;

    if metadata.len() == 0 {
        return Err(anyhow::anyhow!(
            "Downloaded file is empty: {}",
            path.display()
        ));
    }

    // Try to read a small portion to verify file is readable
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Failed to open file for validation: {}", path.display()))?;

    let mut buffer = [0u8; 1024];
    let bytes_read = file
        .read(&mut buffer)
        .with_context(|| format!("Failed to read from file: {}", path.display()))?;

    if bytes_read == 0 {
        return Err(anyhow::anyhow!(
            "File contains no readable data: {}",
            path.display()
        ));
    }

    tracing::info!(
        "Validated {}: {:.2} MB, readable",
        filename,
        metadata.len() as f64 / 1_048_576.0
    );

    Ok(())
}
