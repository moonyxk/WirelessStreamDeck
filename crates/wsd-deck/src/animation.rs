use std::time::Instant;

use crate::RenderedAnimation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationLoop {
    Infinite,
    Count(u32),
}

#[derive(Debug)]
pub struct AnimationPlayback {
    animation: RenderedAnimation,
    started_at: Instant,
    current: usize,
}

impl AnimationPlayback {
    #[must_use]
    pub fn new(animation: RenderedAnimation, started_at: Instant) -> Self {
        Self {
            animation,
            started_at,
            current: 0,
        }
    }

    #[must_use]
    pub fn current(&self) -> &crate::RenderedFrame {
        self.animation.frame(self.current)
    }

    #[must_use]
    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn advance(&mut self, now: Instant) -> bool {
        let Some(index) = self
            .animation
            .frame_index_at(now.saturating_duration_since(self.started_at))
        else {
            return false;
        };
        if index == self.current {
            return false;
        }
        self.current = index;
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use image::RgbaImage;

    use super::*;
    use crate::RenderedFrame;

    fn animation(loop_mode: AnimationLoop) -> RenderedAnimation {
        RenderedAnimation::frames(
            vec![
                RenderedFrame::new(RgbaImage::new(2, 2), Duration::from_millis(10)),
                RenderedFrame::new(RgbaImage::new(2, 2), Duration::from_millis(20)),
            ],
            loop_mode,
        )
        .unwrap()
    }

    #[test]
    fn playback_advances_and_repeats_infinite_animations() {
        let start = Instant::now();
        let mut playback = AnimationPlayback::new(animation(AnimationLoop::Infinite), start);

        assert!(playback.advance(start + Duration::from_millis(20)));
        assert_eq!(playback.current_index(), 1);
        assert!(playback.advance(start + Duration::from_millis(40)));
        assert_eq!(playback.current_index(), 0);
    }

    #[test]
    fn finite_animation_holds_its_last_frame() {
        let start = Instant::now();
        let mut playback = AnimationPlayback::new(animation(AnimationLoop::Count(1)), start);

        assert!(playback.advance(start + Duration::from_secs(1)));
        assert_eq!(playback.current_index(), 1);
        assert!(!playback.advance(start + Duration::from_secs(2)));
    }
}
