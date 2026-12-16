//! A pinça muda as distâncias entre os dedos. Um deslize move o centro
//! dos contatos sem alterar essas distâncias. Coordenadas normalizadas.
use std::collections::HashMap;

type Point = (f32, f32);
type Frame = [(u32, Point); 4];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Pass,
    Hold,
    Pinch,
    Spread,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    OpenLaunchpad,
    CloseLaunchpad,
    ShowDesktop,
    RestoreWindows,
}

impl Motion {
    // O gesto inverso sai da vista atual antes de abrir outra. Consulte a
    // vista real, pois o mouse ou o teclado também podem tê-la fechado.
    pub(super) fn action(self, launchpad_open: bool, desktop_shown: bool) -> Option<Action> {
        match (self, launchpad_open, desktop_shown) {
            (Self::Spread, true, _) => Some(Action::CloseLaunchpad),
            (Self::Spread, false, false) => Some(Action::ShowDesktop),
            (Self::Pinch, false, true) => Some(Action::RestoreWindows),
            (Self::Pinch, false, false) => Some(Action::OpenLaunchpad),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Pinch {
    start: Option<Frame>,
    consumed: bool,
}

fn distance(a: Point, b: Point) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

impl Pinch {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn update(&mut self, contacts: &HashMap<u32, Point>) -> Motion {
        if contacts.is_empty() {
            self.reset();
            return Motion::Pass;
        }
        // Não deixe os três últimos dedos, ao levantar a mão, trocarem de app.
        if self.consumed {
            return Motion::Hold;
        }
        if contacts.len() != 4 {
            self.start = None;
            return Motion::Pass;
        }
        let mut frame = [(0, (0.0, 0.0)); 4];
        for (slot, (&id, &p)) in frame.iter_mut().zip(contacts) {
            *slot = (id, p);
        }
        frame.sort_unstable_by_key(|item| item.0);
        let start = self.start.get_or_insert(frame);
        if start.iter().zip(frame).any(|(a, b)| a.0 != b.0) {
            *start = frame;
            return Motion::Pass;
        }

        let (mut dx, mut dy) = (0.0, 0.0);
        let (mut initial, mut delta) = (0.0, 0.0);
        let (mut opening, mut closing, mut moving) = (0, 0, 0);
        for i in 0..4 {
            let (a, b) = (start[i].1, frame[i].1);
            dx += b.0 - a.0;
            dy += b.1 - a.1;
            moving += (distance(a, b) >= 0.012) as usize;
            for j in 0..i {
                let before = distance(a, start[j].1);
                let change = distance(b, frame[j].1) - before;
                initial += before;
                delta += change;
                opening += (change > 0.01) as usize;
                closing += (change < -0.01) as usize;
            }
        }
        // Com o polegar apoiado, o centro se move junto com os três dedos
        // de cima. Só relaxe a relação se pelo menos um dedo não acompanha
        // o movimento do centro. Quatro dedos em paralelo continuam livres.
        let change = delta.abs() / 6.0;
        let drift = (dx * dx + dy * dy).sqrt() / 4.0;
        let anchored = start.iter().zip(frame).any(|(&(_, (x, y)), (_, (u, v)))| {
            (u - x) * dx + (v - y) * dy <= 0.35 * 4.0 * drift * drift
        });
        // Antes do limiar de 0,018 dos deslizes, sem reagir ao ruído.
        let min_change = if anchored { 0.007_f32.max(drift * 0.4) } else { 0.010_f32.max(drift * 0.9) };
        if change < min_change {
            return Motion::Pass;
        }
        // Exija deslocamento absoluto e relativo, em pelo menos três dos
        // seis pares. Um contato solto ou o salto de um só dedo não basta.
        let pairs = if delta < 0.0 { closing } else { opening };
        if change < 0.045_f32.max(initial / 6.0 * 0.16) || pairs < 3 || moving < 2 {
            return Motion::Hold;
        }
        self.consumed = true;
        if delta < 0.0 { Motion::Pinch } else { Motion::Spread }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinch_brings_windows_back_before_opening_launchpad() {
        assert_eq!(Motion::Spread.action(false, false), Some(Action::ShowDesktop));
        assert_eq!(Motion::Spread.action(false, true), None);
        assert_eq!(Motion::Pinch.action(false, true), Some(Action::RestoreWindows));
        assert_eq!(Motion::Pinch.action(false, false), Some(Action::OpenLaunchpad));
    }

    #[test]
    fn spread_only_dismisses_the_frontmost_launchpad() {
        for desktop in [false, true] {
            assert_eq!(Motion::Pinch.action(true, desktop), None);
            assert_eq!(Motion::Spread.action(true, desktop), Some(Action::CloseLaunchpad));
            assert_eq!(Motion::Pass.action(true, desktop), None);
            assert_eq!(Motion::Hold.action(false, desktop), None);
        }
    }

    // Polegar abaixo dos outros três dedos, IDs não consecutivos.
    fn hand(scale: f32, dx: f32, dy: f32) -> HashMap<u32, Point> {
        [(8, (-0.12, 0.21)), (1, (-0.09, -0.09)), (7, (0.04, -0.14)), (3, (0.17, -0.08))]
            .into_iter()
            .map(|(id, (x, y))| (id, (0.5 + x * scale + dx, 0.5 + y * scale + dy)))
            .collect()
    }

    #[test]
    fn pinch_and_spread_fire_once_until_release() {
        let mut p = Pinch::default();
        assert_eq!(p.update(&hand(1.0, 0.0, 0.0)), Motion::Pass);
        assert_eq!(p.update(&hand(0.94, 0.0, 0.0)), Motion::Hold);
        assert_eq!(p.update(&hand(0.7, 0.02, 0.01)), Motion::Pinch);
        assert_eq!(p.update(&hand(1.0, 0.0, 0.0)), Motion::Hold);
        let mut tail = hand(0.5, 0.0, 0.0);
        tail.remove(&8);
        assert_eq!(p.update(&tail), Motion::Hold);
        assert_eq!(p.update(&HashMap::new()), Motion::Pass);
        assert_eq!(p.update(&hand(0.5, 0.0, 0.0)), Motion::Pass);
        assert_eq!(p.update(&hand(1.0, 0.0, 0.0)), Motion::Spread);
        assert_eq!(p.update(&hand(1.2, 0.0, 0.0)), Motion::Hold);
    }

    #[test]
    fn four_finger_swipes_with_drift_pass_through() {
        for (x, y) in [(0.2, 0.0), (-0.2, 0.0), (0.0, 0.2), (0.0, -0.2), (0.1, 0.16)] {
            let mut p = Pinch::default();
            for i in 0..=20 {
                let t = i as f32 / 20.0;
                assert_eq!(p.update(&hand(1.0 + 0.22 * t, x * t, y * t)), Motion::Pass);
            }
        }
    }

    #[test]
    fn spread_with_thumb_resting_does_not_start_mission_control() {
        let mut p = Pinch::default();
        let start = [(0.43, 0.64), (0.44, 0.46), (0.52, 0.42), (0.60, 0.46)];
        let steps = [(0.0, 0.0), (-0.02, -0.16), (0.0, -0.17), (0.02, -0.16)];
        let mut triggered = false;
        for i in 0..=50 {
            let t = i as f32 / 50.0;
            let contacts = start.iter().zip(steps).enumerate()
                .map(|(id, (&(x, y), (dx, dy)))| (id as u32, (x + dx * t, y + dy * t)))
                .collect();
            let result = p.update(&contacts);
            if t * 0.1225 >= 0.018 {
                assert_ne!(result, Motion::Pass, "reserved before vertical swipe at step {i}");
            }
            if result == Motion::Spread {
                assert!(!triggered);
                triggered = true;
            }
        }
        assert!(triggered);
    }

    #[test]
    fn no_action_when_ids_or_contact_count_change() {
        let mut p = Pinch::default();
        let mut contacts = hand(1.0, 0.0, 0.0);
        p.update(&contacts);
        contacts = hand(0.4, 0.0, 0.0);
        let thumb = contacts.remove(&8).unwrap();
        contacts.insert(9, thumb);
        assert_eq!(p.update(&contacts), Motion::Pass);
        contacts.insert(8, thumb);
        assert_eq!(p.update(&contacts), Motion::Pass);
        assert_eq!(p.update(&hand(1.0, 0.0, 0.0)), Motion::Pass);
        for id in [1, 3, 7] {
            contacts.remove(&id);
            contacts.remove(&9);
            assert_eq!(p.update(&contacts), Motion::Pass);
        }
        assert_eq!(p.update(&hand(0.4, 0.0, 0.0)), Motion::Pass);
    }

    #[test]
    fn isolated_contact_and_noise_do_not_trigger() {
        let mut p = Pinch::default();
        p.update(&hand(1.0, 0.0, 0.0));
        assert_eq!(p.update(&hand(0.99, -0.001, 0.0)), Motion::Pass);
        let mut contacts = hand(1.0, 0.0, 0.0);
        contacts.insert(8, (0.48, 0.43));
        assert_eq!(p.update(&contacts), Motion::Hold);
        p.reset();
        assert_eq!(p.update(&hand(1.0, 0.0, 0.0)), Motion::Pass);
    }
}
