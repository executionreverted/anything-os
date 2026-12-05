//! os-fx: effects the shell and the backdrop share. `prism` is the dithered, channel-split wave
//! transition (WGSL in `prism.wgsl`, a CPU reference in `prism::render`); `color` is OKLab, the
//! multi-stop palettes and the ordered dither. `overlay` is what the effect adds over an element whose
//! pixels are out of reach (dots and a split outline: the shell's attention cues). `gpu` (feature "gpu")
//! runs the effect on wgpu.

pub mod color;
pub mod overlay;
pub mod prism;
#[cfg(feature = "gpu")]
pub mod gpu;

/// The prism shader source, for pipelines built elsewhere.
pub const PRISM_WGSL: &str = include_str!("prism.wgsl");

#[cfg(test)]
mod tests {
    #[test]
    fn prism_shader_validates() {
        let src = super::PRISM_WGSL;
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }
}
