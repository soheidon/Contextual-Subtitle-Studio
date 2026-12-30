use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Emitter;
use tokio::sync::{Mutex as AsyncMutex, MutexGuard};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GpuActiveJob {
    pub task_name: String,
    pub engine: String,
    pub started_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GpuLockStatusEvent {
    pub waiting: bool,
    pub holder_task: Option<String>,
    pub holder_engine: Option<String>,
    pub requester_task: Option<String>,
    pub requester_engine: Option<String>,
}

static GPU_MUTEX: OnceLock<AsyncMutex<()>> = OnceLock::new();
static ACTIVE_JOB: OnceLock<Mutex<Option<GpuActiveJob>>> = OnceLock::new();

fn gpu_mutex() -> &'static AsyncMutex<()> {
    GPU_MUTEX.get_or_init(|| AsyncMutex::new(()))
}

fn active_job_slot() -> &'static Mutex<Option<GpuActiveJob>> {
    ACTIVE_JOB.get_or_init(|| Mutex::new(None))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn current_gpu_job() -> Option<GpuActiveJob> {
    active_job_slot().lock().ok().and_then(|g| g.clone())
}

pub struct GpuExecutionGuard {
    _guard: MutexGuard<'static, ()>,
    app: Option<tauri::AppHandle>,
}

impl Drop for GpuExecutionGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = active_job_slot().lock() {
            *slot = None;
        }
        if let Some(ref app) = self.app {
            let _ = app.emit(
                "gpu-lock-status",
                GpuLockStatusEvent {
                    waiting: false,
                    holder_task: None,
                    holder_engine: None,
                    requester_task: None,
                    requester_engine: None,
                },
            );
        }
    }
}

/// Acquire the centralized GPU execution lock shared by ASR, diarization,
/// Forced Aligner, and local Ollama inference.
pub async fn acquire_gpu_lock(
    app: Option<&tauri::AppHandle>,
    task_name: &str,
    engine: &str,
) -> GpuExecutionGuard {
    let mutex = gpu_mutex();
    let guard = match mutex.try_lock() {
        Ok(g) => g,
        Err(_) => {
            if let Some(app_ref) = app {
                let holder = current_gpu_job();
                let _ = app_ref.emit(
                    "gpu-lock-status",
                    GpuLockStatusEvent {
                        waiting: true,
                        holder_task: holder.as_ref().map(|h| h.task_name.clone()),
                        holder_engine: holder.as_ref().map(|h| h.engine.clone()),
                        requester_task: Some(task_name.to_string()),
                        requester_engine: Some(engine.to_string()),
                    },
                );
            }
            mutex.lock().await
        }
    };

    if let Ok(mut slot) = active_job_slot().lock() {
        *slot = Some(GpuActiveJob {
            task_name: task_name.to_string(),
            engine: engine.to_string(),
            started_at_ms: now_ms(),
        });
    }
    if let Some(app_ref) = app {
        let _ = app_ref.emit(
            "gpu-lock-status",
            GpuLockStatusEvent {
                waiting: false,
                holder_task: Some(task_name.to_string()),
                holder_engine: Some(engine.to_string()),
                requester_task: None,
                requester_engine: None,
            },
        );
    }

    GpuExecutionGuard {
        _guard: guard,
        app: app.cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_gpu_lock_serializes_access_and_tracks_active_job() {
        let g1 = acquire_gpu_lock(None, "asr", "qwen3-asr").await;
        let active = current_gpu_job().expect("active job should be recorded");
        assert_eq!(active.task_name, "asr");
        assert_eq!(active.engine, "qwen3-asr");
        assert!(gpu_mutex().try_lock().is_err());

        drop(g1);
        assert!(current_gpu_job().is_none());

        let g2 = acquire_gpu_lock(None, "align", "forced-aligner").await;
        let active2 = current_gpu_job().expect("second active job should be recorded");
        assert_eq!(active2.task_name, "align");
        assert_eq!(active2.engine, "forced-aligner");
        drop(g2);
        assert!(current_gpu_job().is_none());
    }
}
