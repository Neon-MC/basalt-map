//! The terrain's arithmetic compiled for newer instruction sets as well as the one every
//! x86-64 CPU has. The compiler never reorders or fuses float operations, so every version
//! gives the same bits: base, SSE4, AVX2 and AVX-512 all made the golden chunks, near and far,
//! on a shared GitLab runner's Xeon Platinum 8581C (2026-12-15), so the widest the CPU has runs
//! by default. `tools/simd-golden/run.sh`, or the `simd-golden` CI job, checks them again.
//!
//! `BASALT_SIMD` is `base` (plain x86-64), `sse4`, `avx2`, `avx512`, or `widest` (the widest the
//! CPU has, the default). A set the CPU lacks stops the process rather than quietly running
//! another, so a golden run forced to it can't pass on the wrong copy.

use std::sync::OnceLock;

/// An instruction set the terrain is compiled for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Simd {
    Base,
    Sse4,
    Avx2,
    Avx512,
}

impl Simd {
    pub fn name(self) -> &'static str {
        match self {
            Simd::Base => "base",
            Simd::Sse4 => "sse4",
            Simd::Avx2 => "avx2",
            Simd::Avx512 => "avx512",
        }
    }

    /// Whether this CPU has every feature the set's copy is compiled with.
    fn runs(self) -> bool {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::is_x86_feature_detected as has;
            let sse4 = has!("sse4.2") && has!("popcnt");
            let avx2 = sse4 && has!("avx2") && has!("bmi1") && has!("bmi2") && has!("lzcnt");
            match self {
                Simd::Base => true,
                Simd::Sse4 => sse4,
                Simd::Avx2 => avx2,
                Simd::Avx512 => {
                    avx2 && has!("avx512f") && has!("avx512bw") && has!("avx512dq") && has!("avx512vl")
                }
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            self == Simd::Base
        }
    }
}

/// The instruction set the terrain runs on, picked once from `BASALT_SIMD`.
pub fn simd() -> Simd {
    static PICKED: OnceLock<Simd> = OnceLock::new();
    *PICKED.get_or_init(|| {
        let asked = std::env::var("BASALT_SIMD").unwrap_or_default();
        let widest = [Simd::Avx512, Simd::Avx2, Simd::Sse4, Simd::Base];
        let picked = match asked.as_str() {
            "" | "widest" => widest.into_iter().find(|simd| simd.runs()),
            name => {
                let simd = widest.into_iter().find(|simd| simd.name() == name);
                let simd = simd.unwrap_or_else(|| panic!("BASALT_SIMD={name} isn't base, sse4, avx2, avx512 or widest"));
                assert!(simd.runs(), "BASALT_SIMD={name}, but this CPU can't run it");
                Some(simd)
            }
        };
        picked.unwrap_or(Simd::Base)
    })
}

/// Work for [`widest`] to run on `Args`. `run` is marked `#[inline(always)]`, as is what it
/// calls that should be compiled again: a closure can't be marked, and one too big for the
/// compiler to inline of its own accord was called from every version as the one copy compiled
/// for the oldest CPU.
pub(crate) trait Wide<Args> {
    type Out;

    fn run(args: Args) -> Self::Out;
}

/// Runs `W` on `args` compiled for the instruction set [`simd`] picked.
#[inline(always)]
pub(crate) fn widest<W: Wide<A>, A>(args: A) -> W::Out {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: `simd` only picks a set this CPU has every feature of.
        match simd() {
            Simd::Avx512 => return unsafe { avx512::<W, A>(args) },
            Simd::Avx2 => return unsafe { avx2::<W, A>(args) },
            Simd::Sse4 => return unsafe { sse4::<W, A>(args) },
            Simd::Base => {}
        }
    }
    W::run(args)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse3,ssse3,sse4.1,sse4.2,popcnt")]
unsafe fn sse4<W: Wide<A>, A>(args: A) -> W::Out {
    W::run(args)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse3,ssse3,sse4.1,sse4.2,popcnt,avx,avx2,bmi1,bmi2,lzcnt")]
unsafe fn avx2<W: Wide<A>, A>(args: A) -> W::Out {
    W::run(args)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(
    enable = "sse3,ssse3,sse4.1,sse4.2,popcnt,avx,avx2,bmi1,bmi2,lzcnt,avx512f,avx512bw,avx512dq,avx512vl"
)]
unsafe fn avx512<W: Wide<A>, A>(args: A) -> W::Out {
    W::run(args)
}
