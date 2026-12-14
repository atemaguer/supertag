use sha2::{Digest, Sha256};

use crate::v2::{HarnessExecutionProfile, HarnessKind, Run};

pub const OPERATION_PREFIX: &str = "run-input:";
pub const MAX_INPUTS: usize = 16;
pub const MAX_INPUT_FILES: usize = 100;

pub fn operation_id(artifact_id: &str) -> String {
    format!(
        "{OPERATION_PREFIX}{:x}",
        Sha256::digest(artifact_id.as_bytes())
    )
}

pub fn input_root(attempt_id: &str) -> String {
    format!("inputs/{:x}", Sha256::digest(attempt_id.as_bytes()))
}

/// Whether `harness` can take a Run's artifact inputs on some Worker Host.
pub fn supports_harness(harness: HarnessKind) -> bool {
    crate::harness::has_anywhere(harness, crate::harness::ARTIFACT_INPUTS)
}

pub fn supports(run: &Run, harness: HarnessKind, profile: &HarnessExecutionProfile) -> bool {
    run.input_artifacts.is_empty()
        || (profile.run_artifact_inputs
            && crate::harness::lane_has(harness, crate::harness::ARTIFACT_INPUTS, profile)
            && run.workspace.is_some()
            && run
                .allowed_actions
                .iter()
                .any(|action| action == "files:read"))
}
