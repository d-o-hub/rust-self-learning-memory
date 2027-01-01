//! Real embedding model implementation using ONNX runtime
//!
//! This module provides actual ONNX-based embedding model implementation
//! that runs locally when the 'local-embeddings' feature is enabled.

use crate::embeddings::config::LocalConfig;
use anyhow::Result;

#[cfg(feature = "local-embeddings")]
use anyhow::Context;

#[cfg(feature = "local-embeddings")]
use {ort::environment::Environment, ort::ep::CPU, ort::session::Session, tokenizers::Tokenizer};

#[cfg(all(feature = "local-embeddings", feature = "reqwest"))]
use crate::embeddings::real_model::download::load_artifact;

// ORT permits only one environment per process, including concurrent loads.
static ENVIRONMENT: std::sync::LazyLock<ort::Result<Environment>> =
    std::sync::LazyLock::new(|| ort::init().build());

/// Real embedding model using ONNX runtime
#[cfg(feature = "local-embeddings")]
pub struct RealEmbeddingModel {
    #[allow(dead_code)] // Stored for model identification and debugging
    name: String,
    #[allow(dead_code)] // Stored for dimension validation and compatibility checks
    dimension: usize,
    #[allow(dead_code)] // Used in async spawn_blocking, compiler doesn't see cross-async usage
    tokenizer: Option<Tokenizer>,
    #[allow(dead_code)] // Used in async spawn_blocking, compiler doesn't see cross-async usage
    session: std::sync::Arc<tokio::sync::Mutex<Session>>,
}

#[cfg(feature = "local-embeddings")]
impl RealEmbeddingModel {
    /// Create a new real embedding model
    pub fn new(name: String, dimension: usize, tokenizer: Tokenizer, session: Session) -> Self {
        Self {
            name,
            dimension,
            tokenizer: Some(tokenizer),
            session: std::sync::Arc::new(tokio::sync::Mutex::new(session)),
        }
    }

    /// Generate real embedding using ONNX model
    pub async fn generate_real_embedding(&self, text: &str) -> Result<Vec<f32>> {
        let tokenizer = self.tokenizer.clone().context("Tokenizer not available")?;
        let text = text.to_owned();
        let session = self.session.clone();

        // Both tokenization and ONNX inference wait synchronously.
        let embedding = tokio::task::spawn_blocking(move || {
            let encodings = tokenizer
                .encode(text.as_str(), &tokenizers::EncodeOptions::no_specials())
                .wait()
                .map_err(|e| anyhow::anyhow!("Failed to encode text: {e}"))?;

            let encoding = encodings
                .first()
                .context("Tokenizer returned no encoding")?;
            let input_ids: Vec<i64> = encoding.ids().iter().map(|&id| i64::from(id)).collect();
            let attention_mask: Vec<i64> = encoding.attention_mask().map_or_else(
                || vec![1; input_ids.len()],
                |mask| mask.iter().map(|&m| i64::from(m)).collect(),
            );

            // Prepare input tensors using ndarray
            let input_ids_array = ndarray::Array1::from_vec(input_ids).into_dyn();
            let attention_mask_array = ndarray::Array1::from_vec(attention_mask).into_dyn();

            // Convert to ORT tensor references
            let input_ids_tensor =
                ort::value::TensorRef::from_array_view(input_ids_array.view())
                    .map_err(|e| anyhow::anyhow!("Failed to create input_ids tensor: {e}"))?;
            let attention_mask_tensor =
                ort::value::TensorRef::from_array_view(attention_mask_array.view())
                    .map_err(|e| anyhow::anyhow!("Failed to create attention_mask tensor: {e}"))?;

            // Lock the session for exclusive access
            let mut session_guard = session.blocking_lock();
            let mut outputs = session_guard
                .run(ort::inputs! {
                    "input_ids" => input_ids_tensor,
                    "attention_mask" => attention_mask_tensor
                })
                .map_err(|e| anyhow::anyhow!("ONNX session run failed: {e}"))?;

            // Extract embeddings from output (typically last hidden state pooled)
            let output = outputs.remove("last_hidden_state").ok_or_else(|| {
                anyhow::anyhow!("Missing 'last_hidden_state' output from ONNX model")
            })?;
            let embedding_array: ndarray::ArrayViewD<f32> = output.try_extract_array()?;

            // Average pooling over sequence length
            let shape = embedding_array.shape();
            if shape.len() != 3 {
                return Err(anyhow::anyhow!("Unexpected output shape: {shape:?}"));
            }

            let batch_size = shape[0];
            let seq_length = shape[1];
            let hidden_size = shape[2];

            if batch_size != 1 {
                return Err(anyhow::anyhow!("Expected batch size 1, got {batch_size}"));
            }

            // Average pooling over sequence length
            let mut pooled_embedding = vec![0.0f32; hidden_size];
            let data = embedding_array
                .as_slice()
                .ok_or_else(|| anyhow::anyhow!("Failed to convert embedding array to slice"))?;

            // Clippy: Indexing is necessary for accumulation across sequence dimension
            #[expect(clippy::needless_range_loop)]
            for seq_idx in 0..seq_length {
                for hidden_idx in 0..hidden_size {
                    let idx = seq_idx * hidden_size + hidden_idx;
                    pooled_embedding[hidden_idx] += data[idx];
                }
            }

            // Average the pooled embedding
            for value in &mut pooled_embedding {
                *value /= seq_length as f32;
            }

            Ok(pooled_embedding)
        })
        .await
        .map_err(|e| anyhow::anyhow!("Task execution failed: {e}"))??;

        // Normalize the embedding
        let normalized_embedding = crate::embeddings::provider::utils::normalize_vector(embedding);

        Ok(normalized_embedding)
    }

    /// Try to load real ONNX model
    ///
    /// Attempts to load the model from cache. If files don't exist and
    /// the `reqwest` feature is enabled, automatically downloads them
    /// from `HuggingFace` Hub.
    pub async fn try_load_from_cache(
        config: &LocalConfig,
        cache_dir: &std::path::Path,
    ) -> Result<Self> {
        let base_url = format!("https://huggingface.co/{}/resolve/main", config.model_name);
        Self::load_from(config, cache_dir, &base_url).await
    }

    async fn load_from(
        config: &LocalConfig,
        cache_dir: &std::path::Path,
        base_url: &str,
    ) -> Result<Self> {
        let name = config.model_name.replace('/', "_");
        let model_path = cache_dir.join(format!("{name}.onnx"));
        let tokenizer_path = cache_dir.join(format!("{name}_tokenizer.json"));
        // A manually installed pair is sufficient, even without a config file.
        let missing = !tokio::fs::try_exists(&model_path).await?
            || !tokio::fs::try_exists(&tokenizer_path).await?;

        let digest = config.expected_sha256.clone();
        let limit = config.max_artifact_bytes;
        let session = load_artifact(base_url, &model_path, move |path| {
            crate::embeddings::config::verify_model_artifact(path, digest.as_deref(), limit)?;
            let environment = ENVIRONMENT
                .as_ref()
                .map_err(|e| anyhow::anyhow!("Failed to initialize ONNX Runtime: {e}"))?;
            Session::builder(environment)
                .map_err(|e| anyhow::anyhow!("Failed to create session builder: {e}"))?
                .with_execution_providers([CPU::default().build()])
                .map_err(|e| anyhow::anyhow!("Failed to configure execution providers: {e}"))?
                .commit_from_file(path)
                .map_err(|e| anyhow::anyhow!("Failed to load ONNX model: {e}"))
        })
        .await?;
        let tokenizer = load_artifact(base_url, &tokenizer_path, |path| {
            tokenizers::from_file(path)
                .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {e}"))
        })
        .await?;
        if missing {
            let config_path = cache_dir.join(format!("{name}_config.json"));
            load_artifact(base_url, &config_path, |path| {
                serde_json::from_reader::<_, serde_json::Map<String, serde_json::Value>>(
                    std::fs::File::open(path)?,
                )?;
                Ok(())
            })
            .await?;
        }

        tracing::info!(
            "Successfully loaded real ONNX model from {path}",
            path = model_path.display()
        );

        Ok(Self::new(
            config.model_name.clone(),
            config.embedding_dimension,
            tokenizer,
            session,
        ))
    }
}

/// Stubs for when local-embeddings feature is not enabled
#[cfg(not(feature = "local-embeddings"))]
pub struct RealEmbeddingModel {
    name: String,
    dimension: usize,
}

#[cfg(not(feature = "local-embeddings"))]
impl RealEmbeddingModel {
    /// Create a stub real embedding model
    pub fn new(name: String, dimension: usize, _tokenizer: (), _session: ()) -> Self {
        Self { name, dimension }
    }

    /// Try to load real model (always fails without feature)
    #[expect(clippy::unused_async)]
    pub async fn try_load_from_cache(
        _config: &LocalConfig,
        _cache_dir: &std::path::Path,
    ) -> Result<Self> {
        Err(anyhow::anyhow!(
            "Real embedding model not available - enable local-embeddings feature and ensure ONNX models are available"
        ))
    }

    /// Generate real embedding (always fails without feature)
    #[expect(clippy::unused_async)]
    pub async fn generate_real_embedding(&self, _text: &str) -> Result<Vec<f32>> {
        Err(anyhow::anyhow!(
            "Real embedding model not available - enable local-embeddings feature"
        ))
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod cache_tests;
