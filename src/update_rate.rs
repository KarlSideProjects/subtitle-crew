use std::{collections::VecDeque, time::Duration};

const SAMPLE_WINDOW: Duration = Duration::from_secs(4);
const WARMUP: Duration = Duration::from_secs(1);
const STALL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Rate {
    samples: VecDeque<(Duration, u64)>,
    last_progress: Duration,
}

impl Rate {
    pub(super) fn tick(&mut self, elapsed: Duration, done: u64, total: u64) -> String {
        if total > 0 && done >= total {
            return String::new();
        }

        if let Some(&(previous_time, previous_done)) = self.samples.back() {
            if elapsed < previous_time || done < previous_done {
                *self = Self::default();
                self.last_progress = elapsed;
            } else if done > previous_done {
                if elapsed.saturating_sub(self.last_progress) >= STALL {
                    self.samples.clear();
                }
                self.last_progress = elapsed;
            }
        } else if done > 0 {
            self.last_progress = elapsed;
        }

        self.samples.push_back((elapsed, done));
        let window_start = elapsed.saturating_sub(SAMPLE_WINDOW);
        while self
            .samples
            .get(1)
            .is_some_and(|sample| sample.0 <= window_start)
        {
            self.samples.pop_front();
        }

        if elapsed.saturating_sub(self.last_progress) >= STALL {
            return "目前沒有收到新資料".into();
        }

        let (start, start_done) = self.samples[0];
        let span = elapsed - start;
        if span < WARMUP || done == start_done {
            return "正在估算下載速度".into();
        }

        let bytes_per_second = (done - start_done) as f64 / span.as_secs_f64();
        let speed = if bytes_per_second >= 1_000_000.0 {
            format!("{:.1} MB/s", bytes_per_second / 1_000_000.0)
        } else if bytes_per_second >= 1_000.0 {
            format!("{:.1} KB/s", bytes_per_second / 1_000.0)
        } else if bytes_per_second >= 1.0 {
            format!("{bytes_per_second:.0} B/s")
        } else {
            "低於 1 B/s".into()
        };

        if total == 0 {
            return speed;
        }

        let seconds = (total - done) as f64 / bytes_per_second;
        if seconds > 3600.0 {
            format!("{speed}　·　預計剩餘超過 1 小時")
        } else if seconds > 60.0 {
            format!("{speed}　·　預計剩餘 {} 分鐘", (seconds / 60.0).ceil())
        } else {
            format!("{speed}　·　預計剩餘 {} 秒", seconds.ceil())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_from_recent_download_data() {
        let mut rate = Rate::default();
        let total = 30_000_000;
        assert_eq!(rate.tick(Duration::ZERO, 0, total), "正在估算下載速度");
        assert_eq!(
            rate.tick(Duration::from_millis(250), 400_000, total),
            "正在估算下載速度"
        );
        assert_eq!(
            rate.tick(Duration::from_secs(1), 2_400_000, total),
            "2.4 MB/s　·　預計剩餘 12 秒"
        );
        for second in 2..=8 {
            rate.tick(Duration::from_secs(second), (second + 2) * 800_000, total);
        }
        assert_eq!(
            rate.tick(Duration::from_secs(9), 8_800_000, total),
            "800.0 KB/s　·　預計剩餘 27 秒"
        );
    }

    #[test]
    fn hides_estimate_while_stalled_and_after_completion() {
        let mut rate = Rate::default();
        let total = 1_000;
        rate.tick(Duration::ZERO, 0, total);
        assert_eq!(
            rate.tick(Duration::from_secs(2), 0, total),
            "目前沒有收到新資料"
        );
        assert_eq!(
            rate.tick(Duration::from_millis(2250), 400, total),
            "正在估算下載速度"
        );
        assert_eq!(
            rate.tick(Duration::from_millis(3250), 999, total),
            "599 B/s　·　預計剩餘 1 秒"
        );
        assert_eq!(
            rate.tick(Duration::from_millis(5250), 999, total),
            "目前沒有收到新資料"
        );
        assert_eq!(rate.tick(Duration::from_millis(5500), total, total), "");
    }

    #[test]
    fn shows_speed_without_an_estimate_for_unknown_size() {
        let mut rate = Rate::default();
        rate.tick(Duration::ZERO, 0, 0);
        assert_eq!(rate.tick(Duration::from_secs(1), 500, 0), "500 B/s");
    }
}
