pub const WORK: u64 = 20 * 60;
pub const BONUS: u64 = 3 * 60;
pub const LIMIT: u64 = WORK + BONUS;

pub struct Rest {
    pub duration: u64,
    pub points: u64,
    pub title: String,
}

#[derive(Default)]
pub struct Session {
    pub cycle: u64,
    pub score: u64,
}

impl Session {
    pub fn rest(&self, worked: u64) -> Rest {
        let long = self.cycle == 2;
        let double = worked.abs_diff(WORK) <= BONUS;
        Rest {
            duration: if long { 600 } else { 30 },
            points: (if long { 50 } else { 10 }) * if double { 2 } else { 1 },
            title: format!(
                "{} - {}",
                if long {
                    "大休息".to_owned()
                } else {
                    format!("小休息 ({}/3)", self.cycle + 1)
                },
                if double { "双倍生效" } else { "基础分" }
            ),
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
        for (worked, points) in [(1019, 10), (1020, 20), (1200, 20), (1380, 20), (1381, 10)] {
            assert_eq!(session.rest(worked).points, points);
        }
        for (duration, points) in [(30, 10), (30, 10), (600, 50), (30, 10)] {
            let rest = session.rest(0);
            assert_eq!((rest.duration, rest.points), (duration, points));
            session.finish(&rest);
        }
        assert_eq!(session.score, 80);
    }
}
