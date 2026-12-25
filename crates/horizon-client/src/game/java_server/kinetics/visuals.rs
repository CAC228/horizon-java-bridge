//! A snapshot for the integrated client's renderer. The server owns the
//! transmission and the item jobs. Rendering never calls into the JVM.
use super::{Level, Pos};
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock, RwLock};

const MODELS: [&str; 5] = [
    "create:block/cogwheel",
    "create:block/large_cogwheel",
    "create:block/shaft",
    "create:block/belt_pulley",
    "create:block/mechanical_press/head",
];

const BANDS: [[&str; 2]; 3] = [
    ["create:block/belt/start", "create:block/belt/start_bottom"],
    [
        "create:block/belt/middle",
        "create:block/belt/middle_bottom",
    ],
    ["create:block/belt/end", "create:block/belt/end_bottom"],
];

pub(in crate::game) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("HORIZON_FORGE1201_ANIMATE").as_deref() == Ok("1"))
}
pub(in crate::game) fn register(names: &mut Vec<String>) {
    if enabled() {
        names.extend(MODELS.iter().map(|s| s.to_string()));
        names.extend(BANDS.iter().flatten().map(|s| s.to_string()));
    }
}

pub(in crate::game) struct Pose {
    pub pos: Pos,
    pub block: &'static str,
    pub model: Option<&'static str>,
    pub radius: f32,
    axis: &'static str,
    angle: f32,
    rpm: f32,
    stroke: f32,
    belt: Option<(usize, f32, f32)>,
}
type Frames = HashMap<String, Arc<Vec<Pose>>>;
static FRAMES: LazyLock<RwLock<Frames>> = LazyLock::new(Default::default);

pub(super) fn publish(dim: &str, level: &Level) {
    let frame = level
        .motion
        .iter()
        .filter_map(|(&pos, r)| {
            let name = r.part.name;
            let model = match name {
                "cogwheel" => Some(MODELS[0]),
                "large_cogwheel" => Some(MODELS[1]),
                "shaft" => Some(MODELS[2]),
                "belt" if r.part.segment != "middle" => Some(MODELS[3]),
                "mechanical_press" => Some(MODELS[4]),
                "water_wheel" | "large_water_wheel" | "belt" => None,
                _ => return None,
            };
            let stroke =
                level
                    .jobs
                    .get(&pos)
                    .zip(level.drive.as_ref())
                    .map_or(0., |(job, drive)| {
                        let phase = job.elapsed as f32 / drive.press_cycle.max(1) as f32;
                        press_stroke(phase)
                    });
            let radius = if name == "large_water_wheel" {
                2.25
            } else {
                1.25
            };
            Some(Pose {
                pos,
                block: name,
                model,
                radius,
                axis: r.part.axis,
                angle: r.degrees,
                rpm: r.rpm,
                stroke,
                belt: (name == "belt").then(|| {
                    let section = match r.part.segment {
                        "start" => 0,
                        "end" => 2,
                        _ => 1,
                    };
                    (section, r.travel, r.rate.clamp(-0.5, 0.5))
                }),
            })
        })
        .collect();
    let mut frames = FRAMES.write().unwrap_or_else(|e| e.into_inner());
    frames.insert(dim.to_owned(), Arc::new(frame));
}

fn press_stroke(phase: f32) -> f32 {
    let t = (1. - (phase * 2. - 1.).abs()).clamp(0., 1.);
    1.08 * t * t * (3. - 2. * t)
}

pub(in crate::game) fn read(dim: &str) -> Option<Arc<Vec<Pose>>> {
    if !enabled() {
        return None;
    }
    FRAMES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(dim)
        .cloned()
}

impl Pose {
    pub fn band(&self, origin: Vec3, partial: f32) -> Option<(Mat4, [&'static str; 2], f32)> {
        let (section, travel, speed) = self.belt?;
        let turn = match self.axis {
            "east" => 1.,
            "north" => 2.,
            "west" => -1.,
            _ => 0.,
        };
        let c = Vec3::splat(0.5);
        let matrix = Mat4::from_translation(origin + c)
            * Mat4::from_rotation_y(turn * std::f32::consts::FRAC_PI_2)
            * Mat4::from_translation(-c);
        Some((
            matrix,
            BANDS[section],
            (travel + speed * partial.clamp(0., 1.)).rem_euclid(1.),
        ))
    }

    pub fn transform(&self, origin: Vec3, partial: f32) -> Mat4 {
        use std::f32::consts::FRAC_PI_2;
        let center = Vec3::splat(0.5);
        let pivot = Mat4::from_translation(origin + center);
        if self.block == "mechanical_press" {
            let turns = match self.axis {
                "east" => 1.,
                "south" => 2.,
                "west" => 3.,
                _ => 0.,
            };
            return pivot
                * Mat4::from_rotation_y(-turns * FRAC_PI_2)
                * Mat4::from_translation(-center - Vec3::Y * self.stroke);
        }
        let around = if self.block == "belt" {
            if matches!(self.axis, "east" | "west") {
                "z"
            } else {
                "x"
            }
        } else {
            self.axis
        };
        let axis = match around {
            "x" | "east" | "west" => Mat4::from_rotation_z(-FRAC_PI_2),
            "z" | "south" | "north" => Mat4::from_rotation_x(FRAC_PI_2),
            _ => Mat4::IDENTITY,
        };
        let odd = (self.pos[0] ^ self.pos[1] ^ self.pos[2]) & 1 != 0;
        let phase = if odd {
            match self.block {
                "cogwheel" => 22.5,
                "large_cogwheel" => 11.25,
                _ => 0.,
            }
        } else {
            0.
        };
        let angle = self.angle + partial.clamp(0., 1.) * self.rpm * 0.3 + phase;
        pivot * axis * Mat4::from_rotation_y(angle.to_radians()) * Mat4::from_translation(-center)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn press_returns_and_part_turns_about_center() {
        assert_eq!(press_stroke(0.), 0.);
        assert_eq!(press_stroke(1.), 0.);
        assert!((press_stroke(0.5) - 1.08).abs() < 0.001);
        let mut p = Pose {
            pos: [0; 3],
            block: "shaft",
            model: None,
            radius: 0.,
            axis: "z",
            angle: 0.,
            rpm: 0.,
            stroke: 0.,
            belt: None,
        };
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let at = |p: &Pose, t| p.transform(origin, t);
        assert_eq!(at(&p, 0.), at(&p, 1.));
        p.rpm = 32.;
        assert_ne!(at(&p, 0.), at(&p, 1.));
        assert!(
            at(&p, 1.)
                .transform_point3(Vec3::splat(0.5))
                .abs_diff_eq(origin + Vec3::splat(0.5), 0.0001)
        );
    }
}
