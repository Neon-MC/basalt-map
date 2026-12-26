//! Sonda opcional de desempenho da thread de UI.
//!
//! Sem a feature `perf-probe` todos os métodos são no-op. Com a feature, os
//! callbacks de arraste/zoom/pinça registram a taxa de eventos, o tempo de
//! `sync_ui` e o tempo de renderização de cada quadro (via
//! `set_rendering_notifier`), emitindo um resumo a cada segundo para o log e
//! para a HUD de diagnóstico.

use std::time::Duration;

#[cfg(feature = "perf-probe")]
use slint::RenderingState;

#[cfg(feature = "perf-probe")]
mod enabled {
    use super::RenderingState;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    const REPORT_INTERVAL: Duration = Duration::from_secs(1);

    #[derive(Default)]
    struct Stats {
        pan_events: u64,
        zoom_events: u64,
        pinch_events: u64,
        missing_views: u64,
        sync_calls: u64,
        sync_ui_total: Duration,
        sync_ui_max: Duration,
    }

    impl Stats {
        fn is_empty(&self) -> bool {
            self.pan_events == 0
                && self.zoom_events == 0
                && self.pinch_events == 0
                && self.missing_views == 0
                && self.sync_ui_total.is_zero()
        }
    }

    #[derive(Default)]
    struct FrameStats {
        before: Option<Instant>,
        last_end: Option<Instant>,
        render_total: Duration,
        render_max: Duration,
        render_count: u64,
        interval_total: Duration,
        interval_max: Duration,
        interval_count: u64,
    }

    #[derive(Clone, Copy, Default)]
    struct FrameWindow {
        render_total: Duration,
        render_max: Duration,
        render_count: u64,
        interval_total: Duration,
        interval_max: Duration,
        interval_count: u64,
    }

    /// Coletor compartilhado com o callback de renderização do Slint.
    ///
    /// `BeforeRendering`→`AfterRendering` mede o custo de desenhar o quadro;
    /// o intervalo entre dois `AfterRendering` mede o passo entre quadros.
    #[derive(Clone, Default)]
    pub struct FrameProbe {
        inner: Rc<RefCell<FrameStats>>,
    }

    impl FrameProbe {
        /// Recebe as transições de estado de renderização do Slint.
        pub fn on_rendering_state(&self, state: RenderingState) {
            let now = Instant::now();
            let mut stats = self.inner.borrow_mut();
            match state {
                RenderingState::BeforeRendering => {
                    stats.before = Some(now);
                }
                RenderingState::AfterRendering => {
                    if let Some(started) = stats.before.take() {
                        let elapsed = now.saturating_duration_since(started);
                        stats.render_total += elapsed;
                        stats.render_count += 1;
                        if elapsed > stats.render_max {
                            stats.render_max = elapsed;
                        }
                    }
                    if let Some(previous) = stats.last_end.replace(now) {
                        let elapsed = now.saturating_duration_since(previous);
                        stats.interval_total += elapsed;
                        stats.interval_count += 1;
                        if elapsed > stats.interval_max {
                            stats.interval_max = elapsed;
                        }
                    }
                }
                _ => {}
            }
        }

        fn take_window(&self) -> FrameWindow {
            let mut stats = self.inner.borrow_mut();
            let window = FrameWindow {
                render_total: stats.render_total,
                render_max: stats.render_max,
                render_count: stats.render_count,
                interval_total: stats.interval_total,
                interval_max: stats.interval_max,
                interval_count: stats.interval_count,
            };
            stats.render_total = Duration::ZERO;
            stats.render_max = Duration::ZERO;
            stats.render_count = 0;
            stats.interval_total = Duration::ZERO;
            stats.interval_max = Duration::ZERO;
            stats.interval_count = 0;
            window
        }
    }

    fn average_ms(total: Duration, count: u64) -> f64 {
        if count == 0 {
            0.0
        } else {
            total.as_secs_f64() * 1000.0 / count as f64
        }
    }

    fn max_ms(value: Duration) -> f64 {
        value.as_secs_f64() * 1000.0
    }

    /// Acumulador da thread de UI para a feature `perf-probe`.
    pub struct PerfProbe {
        stats: Stats,
        frames: FrameProbe,
        period_started: Instant,
    }

    impl PerfProbe {
        /// Cria a sonda com o início do primeiro intervalo de relatório.
        pub fn new() -> Self {
            Self {
                stats: Stats::default(),
                frames: FrameProbe::default(),
                period_started: Instant::now(),
            }
        }

        /// Devolve o coletor de quadros para registrar no `Window`.
        pub fn frame_probe(&self) -> FrameProbe {
            self.frames.clone()
        }

        /// Conta um evento `pan-by` recebido pela thread de UI.
        pub fn record_pan_event(&mut self) {
            self.stats.pan_events += 1;
        }

        /// Conta um evento `zoom-by` recebido pela thread de UI.
        pub fn record_zoom_event(&mut self) {
            self.stats.zoom_events += 1;
        }

        /// Conta uma atualização de pinça recebida pela thread de UI.
        pub fn record_pinch_event(&mut self) {
            self.stats.pinch_events += 1;
        }

        /// Conta uma verificação de tiles visíveis em que faltou algum tile.
        pub fn record_visible_check(&mut self, missing_tiles: usize) {
            if missing_tiles > 0 {
                self.stats.missing_views += 1;
            }
        }

        /// Registra o tempo total de `sync_ui` (ou da sincronização de câmera).
        pub fn record_sync_ui(&mut self, elapsed: Duration) {
            self.stats.sync_calls += 1;
            self.stats.sync_ui_total += elapsed;
            if elapsed > self.stats.sync_ui_max {
                self.stats.sync_ui_max = elapsed;
            }
        }

        /// Fecha o intervalo atual se já passou um segundo e houve atividade.
        ///
        /// Devolve o resumo de quatro linhas (HUD). O chamador decide como
        /// publicá-lo; sem atividade devolve `None` e reinicia o intervalo.
        pub fn tick(
            &mut self,
            cache_len: usize,
            cache_capacity: usize,
            tile_level: u8,
        ) -> Option<String> {
            let elapsed = self.period_started.elapsed();
            if elapsed < REPORT_INTERVAL {
                return None;
            }
            if self.stats.is_empty() {
                self.stats = Stats::default();
                self.period_started = Instant::now();
                return None;
            }

            let seconds = elapsed.as_secs_f64();
            let pan_per_s = self.stats.pan_events as f64 / seconds;
            let zoom_per_s = self.stats.zoom_events as f64 / seconds;
            let pinch_per_s = self.stats.pinch_events as f64 / seconds;
            let ui_avg = average_ms(self.stats.sync_ui_total, self.stats.sync_calls);
            let frames = self.frames.take_window();
            let frame_avg = average_ms(frames.render_total, frames.render_count);
            let step_avg = average_ms(frames.interval_total, frames.interval_count);
            let mem_mib = (cache_len * 262_144) as f64 / (1024.0 * 1024.0);
            let capacity_mib = (cache_capacity * 262_144) as f64 / (1024.0 * 1024.0);
            let report = format!(
                "pan {pan_per_s:.1}/s · zoom {zoom_per_s:.1}/s · pinça {pinch_per_s:.1}/s · sem_cache {}\n\
                tiles {cache_len}/{cache_capacity} ({mem_mib:.1}/{capacity_mib:.1} MiB) · nível {tile_level} · \
                compose_viewport 0 · compose_overlay 0\n\
                sync_ui {ui_avg:.2}/{:.2} ms (avg/máx) · {} eventos\n\
                quadro {frame_avg:.2}/{:.2} ms · passo {step_avg:.2}/{:.2} ms · {}q",
                self.stats.missing_views,
                max_ms(self.stats.sync_ui_max),
                self.stats.sync_calls,
                max_ms(frames.render_max),
                max_ms(frames.interval_max),
                frames.render_count,
            );

            self.stats = Stats::default();
            self.period_started = Instant::now();
            Some(report)
        }
    }
}

#[cfg(feature = "perf-probe")]
// FrameProbe reexportado apenas quando a feature perf-probe está ligada; em builds
// sem a feature o alias no-op é usado.
pub use enabled::FrameProbe;
#[cfg(feature = "perf-probe")]
pub use enabled::PerfProbe;

#[cfg(not(feature = "perf-probe"))]
/// Sonda no-op usada quando a feature `perf-probe` está desligada.
pub struct PerfProbe;

#[cfg(not(feature = "perf-probe"))]
impl PerfProbe {
    /// Cria a sonda no-op.
    pub fn new() -> Self {
        Self
    }

    /// Ignora um evento `pan-by`.
    pub fn record_pan_event(&mut self) {}

    /// Ignora um evento `zoom-by`.
    pub fn record_zoom_event(&mut self) {}

    /// Ignora uma atualização de pinça.
    pub fn record_pinch_event(&mut self) {}

    /// Ignora uma verificação de tiles visíveis.
    pub fn record_visible_check(&mut self, _missing_tiles: usize) {}

    /// Ignora o tempo total de `sync_ui`.
    pub fn record_sync_ui(&mut self, _elapsed: Duration) {}

    /// Nunca emite relatório.
    pub fn tick(
        &mut self,
        _cache_len: usize,
        _cache_capacity: usize,
        _tile_level: u8,
    ) -> Option<String> {
        None
    }
}
