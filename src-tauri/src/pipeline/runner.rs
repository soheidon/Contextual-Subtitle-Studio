use crate::pipeline::types::PipelinePhase;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

/// Individual pipeline stage identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStage {
    ExtractAudio,
    DetectActivity,
    BuildAsrChunks,
    RunAsrPrimary,
    RunAsrSecondary,
    ForceAlign,
    SplitSubtitles,
    ExportOriginal,
    // Phase 2 only:
    LlmCorrect,
    ReAlign,
    Translate,
    ExportJapanese,
}

impl PipelineStage {
    pub fn is_gpu_stage(self) -> bool {
        matches!(
            self,
            Self::DetectActivity
                | Self::RunAsrPrimary
                | Self::RunAsrSecondary
                | Self::ForceAlign
                | Self::LlmCorrect
                | Self::ReAlign
                | Self::Translate
        )
    }

    pub fn is_phase2_only(self) -> bool {
        matches!(
            self,
            Self::LlmCorrect | Self::ReAlign | Self::Translate | Self::ExportJapanese
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageKind {
    Load,
    Run,
    Release,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageEvent {
    pub stage: PipelineStage,
    pub kind: StageKind,
    pub message: Option<String>,
}

/// Abstract executor enabling unit/integration testing without loading real GPU models.
pub trait StageExecutor {
    fn load(&mut self, stage: PipelineStage) -> Result<(), String>;
    fn run(&mut self, stage: PipelineStage) -> Result<(), String>;
    fn release(&mut self, stage: PipelineStage) -> Result<(), String>;
}

/// Enforces sequential execution (max concurrent GPU inference == 1),
/// strict Phase 1 vs Phase 2 separation, and cancellation before every stage.
pub struct SequentialPipelineRunner<'a> {
    pub phase: PipelinePhase,
    pub cancelled: &'a AtomicBool,
    pub phase1_gate_approved: bool,
    pub events: Vec<StageEvent>,
    active_gpu_stages: usize,
    pub max_concurrent_gpu_stages: usize,
}

impl<'a> SequentialPipelineRunner<'a> {
    pub fn new(phase: PipelinePhase, cancelled: &'a AtomicBool) -> Self {
        Self {
            phase,
            cancelled,
            phase1_gate_approved: false,
            events: Vec::new(),
            active_gpu_stages: 0,
            max_concurrent_gpu_stages: 0,
        }
    }

    pub fn with_phase1_gate_approved(mut self, approved: bool) -> Self {
        self.phase1_gate_approved = approved;
        self
    }

    pub fn stage_order_for_phase(phase: PipelinePhase) -> Vec<PipelineStage> {
        match phase {
            PipelinePhase::Phase1A | PipelinePhase::Phase1B => vec![
                PipelineStage::ExtractAudio,
                PipelineStage::DetectActivity,
                PipelineStage::BuildAsrChunks,
                PipelineStage::RunAsrPrimary,
                PipelineStage::RunAsrSecondary,
                PipelineStage::ForceAlign,
                PipelineStage::SplitSubtitles,
                PipelineStage::ExportOriginal,
            ],
            PipelinePhase::Phase2 => vec![
                PipelineStage::LlmCorrect,
                PipelineStage::ReAlign,
                PipelineStage::Translate,
                PipelineStage::ExportJapanese,
            ],
        }
    }

    pub fn execute(&mut self, executor: &mut dyn StageExecutor) -> Result<StageStatus, String> {
        if self.phase == PipelinePhase::Phase2 && !self.phase1_gate_approved {
            return Err(
                "Phase 1 完了ゲートのユーザー確認が完了するまで Phase 2 は開始できません。"
                    .to_string(),
            );
        }
        let stages = Self::stage_order_for_phase(self.phase);
        for stage in stages {
            if stage.is_phase2_only() && !self.phase.allows_llm_correction() {
                return Err(format!("Phase 1 では Phase 2 ステージ {:?} を実行できません。", stage));
            }
            if self.cancelled.load(Ordering::SeqCst) {
                self.events.push(StageEvent {
                    stage,
                    kind: StageKind::Cancelled,
                    message: Some("Cancelled before stage start".to_string()),
                });
                return Ok(StageStatus::Cancelled);
            }

            if self.active_gpu_stages > 0 {
                return Err("前ステージのGPUリソース解放が確認できていません。".to_string());
            }

            if let Err(err) = executor.load(stage) {
                self.events.push(StageEvent {
                    stage,
                    kind: StageKind::Failed,
                    message: Some(err.clone()),
                });
                let _ = executor.release(stage);
                return Err(err);
            }
            if stage.is_gpu_stage() {
                self.active_gpu_stages += 1;
                self.max_concurrent_gpu_stages =
                    self.max_concurrent_gpu_stages.max(self.active_gpu_stages);
            }
            self.events.push(StageEvent {
                stage,
                kind: StageKind::Load,
                message: None,
            });

            if let Err(err) = executor.run(stage) {
                self.events.push(StageEvent {
                    stage,
                    kind: StageKind::Failed,
                    message: Some(err.clone()),
                });
                let release_res = executor.release(stage);
                if stage.is_gpu_stage() && release_res.is_ok() {
                    self.active_gpu_stages = self.active_gpu_stages.saturating_sub(1);
                }
                return Err(err);
            }
            self.events.push(StageEvent {
                stage,
                kind: StageKind::Run,
                message: None,
            });

            executor.release(stage)?;
            if stage.is_gpu_stage() {
                self.active_gpu_stages = self.active_gpu_stages.saturating_sub(1);
            }
            self.events.push(StageEvent {
                stage,
                kind: StageKind::Release,
                message: None,
            });
        }
        Ok(StageStatus::Completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockExecutor {
        fail_on_release: Option<PipelineStage>,
        fail_on_run: Option<PipelineStage>,
        cancel_after: Option<(PipelineStage, std::sync::Arc<AtomicBool>)>,
    }

    impl StageExecutor for MockExecutor {
        fn load(&mut self, _stage: PipelineStage) -> Result<(), String> {
            Ok(())
        }

        fn run(&mut self, stage: PipelineStage) -> Result<(), String> {
            if self.fail_on_run == Some(stage) {
                return Err(format!("mock run failure on {stage:?}"));
            }
            if let Some((target, ref flag)) = self.cancel_after {
                if target == stage {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            Ok(())
        }

        fn release(&mut self, stage: PipelineStage) -> Result<(), String> {
            if self.fail_on_release == Some(stage) {
                return Err(format!("mock release failure on {stage:?}"));
            }
            Ok(())
        }
    }

    #[test]
    fn test_phase1_runs_sequentially_without_llm_or_translation() {
        let cancel = AtomicBool::new(false);
        let mut runner = SequentialPipelineRunner::new(PipelinePhase::Phase1A, &cancel);
        let mut exec = MockExecutor {
            fail_on_release: None,
            fail_on_run: None,
            cancel_after: None,
        };
        let status = runner.execute(&mut exec).unwrap();
        assert_eq!(status, StageStatus::Completed);
        assert_eq!(runner.max_concurrent_gpu_stages, 1);
        assert!(runner.events.iter().all(|e| !e.stage.is_phase2_only()));
    }

    #[test]
    fn test_cancellation_stops_before_next_stage() {
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let mut runner = SequentialPipelineRunner::new(PipelinePhase::Phase1A, &cancel);
        let mut exec = MockExecutor {
            fail_on_release: None,
            fail_on_run: None,
            cancel_after: Some((PipelineStage::RunAsrPrimary, cancel.clone())),
        };
        let status = runner.execute(&mut exec).unwrap();
        assert_eq!(status, StageStatus::Cancelled);
        assert!(runner
            .events
            .iter()
            .all(|e| e.stage != PipelineStage::RunAsrSecondary || e.kind == StageKind::Cancelled));
    }

    #[test]
    fn test_phase2_rejected_without_user_gate_approval() {
        let cancel = AtomicBool::new(false);
        let mut runner = SequentialPipelineRunner::new(PipelinePhase::Phase2, &cancel);
        let mut exec = MockExecutor {
            fail_on_release: None,
            fail_on_run: None,
            cancel_after: None,
        };
        let res = runner.execute(&mut exec);
        assert!(res.is_err());
        assert!(runner.events.is_empty());

        let mut approved = SequentialPipelineRunner::new(PipelinePhase::Phase2, &cancel)
            .with_phase1_gate_approved(true);
        assert_eq!(approved.execute(&mut exec).unwrap(), StageStatus::Completed);
        assert_eq!(approved.max_concurrent_gpu_stages, 1);
    }

    #[test]
    fn test_unreleased_gpu_stage_blocks_progression() {
        let cancel = AtomicBool::new(false);
        let mut runner = SequentialPipelineRunner::new(PipelinePhase::Phase1A, &cancel);
        let mut exec = MockExecutor {
            fail_on_release: Some(PipelineStage::RunAsrPrimary),
            fail_on_run: None,
            cancel_after: None,
        };
        let res = runner.execute(&mut exec);
        assert!(res.is_err());
        assert!(runner
            .events
            .iter()
            .all(|e| e.stage != PipelineStage::RunAsrSecondary));
    }
}
