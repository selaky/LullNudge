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
        let long = self.cycle == 2;
        let is_double_bonus = worked.abs_diff(WORK) <= BONUS;
        Rest {
            duration: if long { 600 } else { 30 },
            points: (if long { 50 } else { 10 }) * if is_double_bonus { 2 } else { 1 },
            title: format!(
                "{} - {}",
                if long {
                    "大休息".to_owned()
                } else {
                    format!("小休息 ({}/3)", self.cycle + 1)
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
        self.score += rest.points;
        self.cycle = (self.cycle + 1) % 3;
    }
}

#[cfg(test)]
mod tests {
    use super::Session;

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
