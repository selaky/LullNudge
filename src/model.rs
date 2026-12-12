use crate::config::FocusConfig;

pub const WORK: u64 = 20 * 60;
pub const BONUS: u64 = 3 * 60;
pub const LIMIT: u64 = WORK + BONUS;

pub struct Rest {
    pub duration: u64,
    pub points: u64,
    pub title: String,
    pub is_double_bonus: bool,
}

#[derive(Default)]
pub struct Session {
    pub cycle: u64,
    pub score: u64,
}

impl Session {
    pub fn rest(&self, worked: u64) -> Rest {
        self.rest_with_config(worked, FocusConfig::default())
    }

    pub fn rest_with_config(&self, worked: u64, cfg: FocusConfig) -> Rest {
        let long = self.cycle + 1 >= u64::from(cfg.long_rest_interval);
        let is_double_bonus = cfg.is_double_bonus(worked);
        Rest {
            duration: if long {
                u64::from(cfg.long_rest_mins) * 60
            } else {
                u64::from(cfg.short_rest_secs)
            },
            points: (if long { 50 } else { 10 }) * if is_double_bonus { 2 } else { 1 },
            title: format!(
                "{} - {}",
                if long {
                    "大休息".to_owned()
                } else {
                    format!("小休息 ({}/{})", self.cycle + 1, cfg.long_rest_interval)
                },
                if is_double_bonus {
                    "双倍生效"
                } else {
                    "基础分"
                }
            ),
            is_double_bonus,
        }
    }

    pub fn finish(&mut self, rest: &Rest) {
        self.finish_with_config(rest, FocusConfig::default());
    }

    pub fn finish_with_config(&mut self, rest: &Rest, cfg: FocusConfig) {
        self.score += rest.points;
        self.cycle += 1;
        if self.cycle >= u64::from(cfg.long_rest_interval) {
            self.cycle = 0;
        }
    }

    pub fn clamp_cycle(&mut self, cfg: FocusConfig) {
        self.cycle = self
            .cycle
            .min(u64::from(cfg.long_rest_interval.saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FocusPreset;

    #[test]
    fn custom_cycles_and_bonus_boundaries_survive_interval_changes() {
        let mut session = Session::default();
        let mut cfg = FocusPreset::Pomodoro.config();
        for (worked, points) in [(1319, 10), (1320, 20), (1680, 20)] {
            let rest = session.rest_with_config(worked, cfg);
            assert_eq!((rest.duration, rest.points), (300, points));
            assert!(rest.title.contains(&format!("{}/4", session.cycle + 1)));
            session.finish_with_config(&rest, cfg);
        }
        cfg.long_rest_interval = 2;
        session.clamp_cycle(cfg);
        assert_eq!(session.cycle, 1);
        let rest = session.rest_with_config(1681, cfg);
        assert_eq!((rest.duration, rest.points), (900, 50));
        session.finish_with_config(&rest, cfg);
        assert_eq!((session.cycle, session.score), (0, 100));

        cfg.long_rest_interval = 1;
        cfg.bonus_mins = 0;
        for _ in 0..2 {
            let rest = session.rest_with_config(1500, cfg);
            assert_eq!(
                (rest.duration, rest.points, rest.is_double_bonus),
                (900, 50, false)
            );
            session.finish_with_config(&rest, cfg);
            assert_eq!(session.cycle, 0);
        }
    }

    #[test]
    fn original_rest_and_score_rules() {
        let mut session = Session::default();
        for (worked, points, is_double_bonus) in [
            (1019, 10, false),
            (1020, 20, true),
            (1200, 20, true),
            (1380, 20, true),
            (1381, 10, false),
        ] {
            let rest = session.rest(worked);
            assert_eq!(
                (rest.points, rest.is_double_bonus),
                (points, is_double_bonus)
            );
        }
        for (duration, points) in [(30, 10), (30, 10), (600, 50), (30, 10)] {
            let rest = session.rest(0);
            assert_eq!((rest.duration, rest.points), (duration, points));
            session.finish(&rest);
        }
        assert_eq!(session.score, 80);
    }
}
