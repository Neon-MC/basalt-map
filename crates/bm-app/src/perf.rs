//! Sonda opcional de desempenho da thread de UI.
//!
//! Sem a feature `perf-probe` todos os métodos são no-op. Com a feature, os
//! callbacks de arraste/zoom/pinça registram a taxa de eventos e os tempos de
//! `compose_viewport`, `compose_overlay` e `sync_ui`, emitindo um resumo a cada
//! segundo para o log e para a HUD de diagnóstico.

use std::time::Duration;

#[cfg(feature = "perf-probe")]
mod enabled {
    use std::time::{Duration, Instant};

    const REPORT_INTERVAL: Duration = Duration::from_secs(1);

    #[derive(Default)]
    struct Stats {
        pan_events: u64,
        zoom_events: u64,
        pinch_events: u64,
        render_calls: u64,
        render_calls_with_missing_tiles: u64,
        overlay_calls: u64,
        sync_calls: u64,
        compose_viewport_total: Duration,
        compose_viewport_max: Duration,
        compose_overlay_total: Duration,
        compose_overlay_max: Duration,
        sync_ui_total: Duration,
        sync_ui_max: Duration,
    }

    impl Stats {
        fn is_empty(&self) -> bool {
            self.pan_events == 0
                && self.zoom_events == 0
                && self.pinch_events == 0
                && self.render_calls == 0
                && self.overlay_calls == 0
                && self.sync_ui_total.is_zero()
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
        period_started: Instant,
    }

    impl PerfProbe {
        /// Cria a sonda com o início do primeiro intervalo de relatório.
        pub fn new() -> Self {
            Self {
                stats: Stats::default(),
                period_started: Instant::now(),
            }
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

        /// Registra o tempo de `compose_viewport` e se faltou tile no cache.
        pub fn record_compose_viewport(&mut self, elapsed: Duration, missing_tiles: usize) {
            self.stats.render_calls += 1;
            if missing_tiles > 0 {
                self.stats.render_calls_with_missing_tiles += 1;
            }
            self.stats.compose_viewport_total += elapsed;
            if elapsed > self.stats.compose_viewport_max {
                self.stats.compose_viewport_max = elapsed;
            }
        }

        /// Registra o tempo de `compose_overlay`.
        pub fn record_compose_overlay(&mut self, elapsed: Duration) {
            self.stats.overlay_calls += 1;
            self.stats.compose_overlay_total += elapsed;
            if elapsed > self.stats.compose_overlay_max {
                self.stats.compose_overlay_max = elapsed;
            }
        }

        /// Registra o tempo total de `sync_ui`.
        pub fn record_sync_ui(&mut self, elapsed: Duration) {
            self.stats.sync_calls += 1;
            self.stats.sync_ui_total += elapsed;
            if elapsed > self.stats.sync_ui_max {
                self.stats.sync_ui_max = elapsed;
            }
        }

        /// Fecha o intervalo atual se já passou um segundo e houve atividade.
        ///
        /// Devolve o resumo de três linhas (HUD). O chamador decide como
        /// publicá-lo; sem atividade devolve `None` e reinicia o intervalo.
        pub fn tick(&mut self, cache_len: usize) -> Option<String> {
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
            let vp_avg = average_ms(
                self.stats.compose_viewport_total,
                self.stats.render_calls,
            );
            let ov_avg = average_ms(
                self.stats.compose_overlay_total,
                self.stats.overlay_calls,
            );
            let ui_avg = average_ms(self.stats.sync_ui_total, self.stats.sync_calls);
            let report = format!(
                "pan {pan_per_s:.1}/s · zoom {zoom_per_s:.1}/s · pinça {pinch_per_s:.1}/s · tiles {cache_len} · sem_cache {}\ncompose_viewport {vp_avg:.2} ms (máx {:.2})\ncompose_overlay {ov_avg:.2} ms · sync_ui {ui_avg:.2} ms (máx {:.2})",
                self.stats.render_calls_with_missing_tiles,
                max_ms(self.stats.compose_viewport_max),
                max_ms(self.stats.sync_ui_max),
            );

            self.stats = Stats::default();
            self.period_started = Instant::now();
            Some(report)
        }
    }
}

#[cfg(feature = "perf-probe")]
pub use enabled::PerfProbe;

/// Sonda no-op usada quando a feature `perf-probe` está desligada.
#[cfg(not(feature = "perf-probe"))]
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

    /// Ignora o tempo de `compose_viewport`.
    pub fn record_compose_viewport(&mut self, _elapsed: Duration, _missing_tiles: usize) {}

    /// Ignora o tempo de `compose_overlay`.
    pub fn record_compose_overlay(&mut self, _elapsed: Duration) {}

    /// Ignora o tempo total de `sync_ui`.
    pub fn record_sync_ui(&mut self, _elapsed: Duration) {}

    /// Nunca emite relatório.
    pub fn tick(&mut self, _cache_len: usize) -> Option<String> {
        None
    }
}
