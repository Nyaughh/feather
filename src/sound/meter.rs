//! Eight short windows of decoded audio, packed into a single lock-free read.
use rodio::{ChannelCount, Sample, SampleRate, Source};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub(super) type History = Arc<AtomicU64>;

pub(super) struct Metered<S> {
    source: S,
    history: History,
    window: usize,
    count: usize,
    energy: f32,
}

impl<S: Source> Metered<S> {
    pub(super) fn new(source: S, history: History) -> Self {
        let window =
            (source.sample_rate().get() as usize / 25).max(1) * source.channels().get() as usize;
        Self {
            source,
            history,
            window,
            count: 0,
            energy: 0.0,
        }
    }
}

impl<S: Source> Iterator for Metered<S> {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        let sample = self.source.next()?;
        self.energy += sample * sample;
        self.count += 1;
        if self.count == self.window {
            let rms = (self.energy / self.window as f32).sqrt().min(1.0);
            let level = (rms * 255.0).round() as u64;
            let bits = self.history.load(Ordering::Relaxed);
            self.history.store(bits << 8 | level, Ordering::Relaxed);
            self.count = 0;
            self.energy = 0.0;
        }
        Some(sample)
    }
}

impl<S: Source> Source for Metered<S> {
    fn channels(&self) -> ChannelCount {
        self.source.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bars_follow_sample_levels_without_changing_the_audio() {
        let samples: Vec<f32> = [0.0, 0.25, -0.5, 0.0]
            .into_iter()
            .flat_map(|sample| std::iter::repeat_n(sample, 40))
            .collect();
        let pcm = rodio::buffer::SamplesBuffer::new(
            ChannelCount::new(1).unwrap(),
            SampleRate::new(1000).unwrap(),
            samples.clone(),
        );
        let history = History::default();
        let out: Vec<_> = Metered::new(pcm, history.clone()).collect();
        assert_eq!(out, samples);
        assert_eq!(
            history.load(Ordering::Relaxed).to_be_bytes(),
            [0, 0, 0, 0, 0, 64, 128, 0]
        );
    }
}
