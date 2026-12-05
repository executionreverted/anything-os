//! Does a model fit this machine? An estimate per quant, before anything is downloaded:
//!
//!   need = weights (the file size) + KV cache (context × bytes per token) + runtime overhead
//!
//! The KV cache per token comes from the architecture when it is known (Ollama's `model_info`:
//! layers × KV heads × head size × 2 (K and V) × 2 bytes, f16), else from a curve fitted to common
//! models (Llama 3.2 3B ≈ 112 KiB, Llama 3.1 8B ≈ 128 KiB, Qwen2.5 32B ≈ 256 KiB per token): about
//! 48 KiB × √(billions of parameters), on the safe side. The overhead is the compute graph and buffers:
//! 512 MiB plus 5 % of the weights.
//!
//! Verdicts, against a dedicated GPU's free memory and the RAM available now:
//! - fits on GPU: all of it in VRAM (10 % kept free);
//! - partial offload: part in VRAM, the rest in RAM (slower, by how much is shown as the GPU share);
//! - CPU only: no usable GPU (or too little of it helps) but RAM holds it;
//! - too big: not even RAM and VRAM together hold it.

/// The context the estimate assumes unless a model's settings say otherwise.
pub const DEFAULT_CTX: u64 = 8192;
const MIB: u64 = 1 << 20;
const KIB: f64 = 1024.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Gpu,
    /// The share of the model in VRAM, 0..1.
    Partial(f32),
    Cpu,
    TooBig,
}

/// The architecture facts that make the KV cache exact.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Arch {
    pub layers: u64,
    pub kv_heads: u64,
    pub head_dim: u64,
}

/// The machine the estimate is for, bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Machine {
    /// Free memory on a dedicated GPU (0: none that offloads).
    pub vram_free: u64,
    pub ram_available: u64,
}

/// Parameters, billions, from a label ("8B", "3.2B", "135M", "8x7B" counts all experts).
pub fn params_b(label: &str) -> Option<f64> {
    let l = label.trim().to_ascii_lowercase();
    let (n, unit) = l.split_at(l.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'x'))?);
    let n: f64 = match n.split_once('x') {
        Some((a, b)) => a.parse::<f64>().ok()? * b.parse::<f64>().ok()?,
        None => n.parse().ok()?,
    };
    match unit.trim() {
        "b" => Some(n),
        "m" => Some(n / 1000.0),
        "t" => Some(n * 1000.0),
        _ => None,
    }
}

/// Bits per weight of a quant label (Q4_K_M ≈ 4.8, Q8_0 8.5, F16 16), for a size when only the
/// parameter count is known.
pub fn bits_of(quant: &str) -> f64 {
    let q = quant.to_ascii_uppercase();
    let q = q.trim_start_matches("UD-");
    match q {
        _ if q.starts_with("BF16") || q.starts_with("F16") => 16.0,
        _ if q.starts_with("F32") => 32.0,
        _ if q.starts_with("Q8") => 8.5,
        _ if q.starts_with("Q6") => 6.6,
        _ if q.starts_with("Q5") => 5.7,
        _ if q.starts_with("Q4") || q.starts_with("IQ4") => 4.8,
        _ if q.starts_with("Q3") || q.starts_with("IQ3") => 3.9,
        _ if q.starts_with("Q2") || q.starts_with("IQ2") => 3.0,
        _ if q.starts_with("IQ1") => 2.0,
        _ => 4.8,
    }
}

/// KV cache bytes per token of context.
pub fn kv_per_token(arch: Option<Arch>, weights: u64, params: Option<f64>) -> u64 {
    if let Some(a) = arch.filter(|a| a.layers > 0 && a.kv_heads > 0 && a.head_dim > 0) {
        return a.layers * a.kv_heads * a.head_dim * 2 * 2;
    }
    // Without a parameter count, assume ~4.8 bits per weight.
    let b = params.unwrap_or(weights as f64 * 8.0 / 4.8 / 1e9).max(0.1);
    (48.0 * KIB * b.sqrt()) as u64
}

/// The memory a model needs at `ctx` tokens of context.
pub fn need(weights: u64, ctx: u64, arch: Option<Arch>, params: Option<f64>) -> u64 {
    weights + ctx * kv_per_token(arch, weights, params) + 512 * MIB + weights / 20
}

/// The verdict for a model needing `need` bytes.
pub fn verdict(need: u64, m: Machine) -> Verdict {
    let vram = m.vram_free.saturating_sub(m.vram_free / 10);
    let ram = m.ram_available.saturating_sub(m.ram_available / 10);
    if vram > 0 && need <= vram {
        return Verdict::Gpu;
    }
    if need > vram + ram {
        return Verdict::TooBig;
    }
    // Less than a fifth of the model on the GPU barely helps: say CPU.
    let share = if vram == 0 { 0.0 } else { vram as f32 / need as f32 };
    if share >= 0.2 {
        Verdict::Partial(share.min(0.99))
    } else if need <= ram {
        Verdict::Cpu
    } else {
        Verdict::Partial(share.max(0.01))
    }
}

/// One step: the verdict for a model file of `weights` bytes.
pub fn estimate(weights: u64, ctx: u64, arch: Option<Arch>, params: Option<f64>, m: Machine) -> Verdict {
    verdict(need(weights, ctx, arch, params), m)
}

#[cfg(test)]
mod tests {
    use super::*;
    const GIB: u64 = 1 << 30;

    #[test]
    fn parameter_labels() {
        assert_eq!(params_b("8B"), Some(8.0));
        assert_eq!(params_b("3.2B"), Some(3.2));
        assert_eq!(params_b("135M"), Some(0.135));
        assert_eq!(params_b("8x7B"), Some(56.0));
        assert_eq!(params_b("latest"), None);
        assert_eq!(params_b(""), None);
    }

    #[test]
    fn quant_bits() {
        assert_eq!(bits_of("Q4_K_M"), 4.8);
        assert_eq!(bits_of("q8_0"), 8.5);
        assert_eq!(bits_of("UD-Q4_K_XL"), 4.8);
        assert_eq!(bits_of("BF16"), 16.0);
        assert_eq!(bits_of("IQ2_XXS"), 3.0);
    }

    #[test]
    fn kv_cache_exact_and_estimated() {
        // Llama 3.1 8B: 32 layers, 8 KV heads of 128: 128 KiB per token.
        let llama8 = Arch { layers: 32, kv_heads: 8, head_dim: 128 };
        assert_eq!(kv_per_token(Some(llama8), 0, None), 128 * 1024);
        // The curve is on the safe side of the real figure, and not wildly so.
        let est = kv_per_token(None, 4_900_000_000, Some(8.0));
        assert!(est >= 128 * 1024 && est < 192 * 1024, "{est}");
        // A missing parameter count comes from the file size.
        assert!(kv_per_token(None, 4_900_000_000, None) > 100 * 1024);
    }

    #[test]
    fn verdicts_on_a_12_gib_card() {
        let m = Machine { vram_free: 12 * GIB, ram_available: 24 * GIB };
        // An 8B Q4 (4.9 GB) at 8K: about 6.5 GB: on the GPU.
        assert_eq!(estimate(4_920_000_000, 8192, None, Some(8.0), m), Verdict::Gpu);
        // A 32B Q4 (19.9 GB): partly on the GPU.
        match estimate(19_900_000_000, 8192, None, Some(32.0), m) {
            Verdict::Partial(s) => assert!(s > 0.4 && s < 0.6, "{s}"),
            v => panic!("{v:?}"),
        }
        // A 70B Q4 (42.5 GB): too big for 12 + 24.
        assert_eq!(estimate(42_500_000_000, 8192, None, Some(70.0), m), Verdict::TooBig);
        // A long context alone can push a model off the GPU.
        assert_ne!(estimate(4_920_000_000, 131_072, Some(Arch { layers: 32, kv_heads: 8, head_dim: 128 }), Some(8.0), m), Verdict::Gpu);
    }

    #[test]
    fn verdicts_without_a_gpu() {
        let m = Machine { vram_free: 0, ram_available: 16 * GIB };
        assert_eq!(estimate(2_000_000_000, 8192, None, Some(3.2), m), Verdict::Cpu);
        assert_eq!(estimate(19_900_000_000, 8192, None, Some(32.0), m), Verdict::TooBig);
        // A tiny GPU that holds under a fifth: CPU.
        let m = Machine { vram_free: GIB, ram_available: 32 * GIB };
        assert_eq!(estimate(9_000_000_000, 8192, None, Some(14.0), m), Verdict::Cpu);
    }
}
