use super::EffectsError;

/// Optional world-only color grading performed by a post-processing shader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostProcess {
    pub(crate) tint: [f32; 3],
    pub(crate) grayscale: f32,
    pub(crate) vignette: f32,
}

impl PostProcess {
    /// Creates a color grade. Components and strengths must be in 0 through 1.
    pub fn new(tint: [f32; 3], grayscale: f32, vignette: f32) -> Result<Self, EffectsError> {
        if tint
            .into_iter()
            .chain([grayscale, vignette])
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
        {
            return Err(EffectsError::Invalid("post-processing"));
        }
        Ok(Self {
            tint,
            grayscale,
            vignette,
        })
    }
}
