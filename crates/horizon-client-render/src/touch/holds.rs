//! Which bound actions fingers hold. Several fingers can hold one action (the use and shield
//! buttons, the attack button and a still hold): the first presses it and the last lets go.

/// The held actions, once for each finger holding one.
#[derive(Default)]
pub struct Holds(Vec<&'static str>);

impl Holds {
    /// A finger takes `action`: whether that presses it.
    pub fn press(&mut self, action: &'static str) -> bool {
        let first = !self.contains(action);
        self.0.push(action);
        first
    }

    /// A finger lets go of `action`: whether that releases it.
    pub fn release(&mut self, action: &str) -> bool {
        if let Some(i) = self.0.iter().position(|a| *a == action) {
            self.0.remove(i);
        }
        !self.contains(action)
    }

    pub fn contains(&self, action: &str) -> bool {
        self.0.iter().any(|a| *a == action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_action_lasts_until_its_last_finger_lifts() {
        let mut holds = Holds::default();
        assert!(holds.press("key.use"));
        assert!(!holds.press("key.use"));
        assert!(!holds.release("key.use"));
        assert!(holds.contains("key.use"));
        assert!(holds.release("key.use"));
        assert!(!holds.contains("key.use"));
    }
}
