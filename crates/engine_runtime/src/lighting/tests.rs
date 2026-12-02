use super::*;
use crate::{Transform2d, Vec2};

fn light() -> PointLight {
    PointLight {
        radius: 5.0,
        intensity: 1.0,
        color: [1.0, 0.5, 0.2],
        shadows: true,
        flicker: None,
    }
}

#[test]
fn day_night_interpolates_across_midnight_and_rejects_bad_keys() {
    let cycle = DayNightLighting::new(vec![
        AmbientKey {
            minute: 360,
            color: [1.0; 3],
        },
        AmbientKey {
            minute: 1080,
            color: [0.0; 3],
        },
    ])
    .unwrap();
    assert_eq!(cycle.sample(360.0).unwrap(), [1.0; 3]);
    assert_eq!(cycle.sample(720.0).unwrap(), [0.5; 3]);
    assert_eq!(cycle.sample(0.0).unwrap(), [0.5; 3]);
    assert!(cycle.sample(1440.0).is_err());
    assert!(
        DayNightLighting::new(vec![
            AmbientKey {
                minute: 2,
                color: [1.0; 3]
            };
            2
        ])
        .is_err()
    );
}

#[test]
fn world_lights_resolve_transforms_and_failed_collection_is_atomic() {
    let mut world = World::new();
    let entity = world
        .spawn_object(Transform2d {
            position: Vec2::new(4.0, 7.0),
            ..Transform2d::default()
        })
        .unwrap();
    world.insert(entity, light()).unwrap();
    let mut lighting = Lighting::new([0.2; 3]).unwrap();
    lighting.add_world_lights(&world, Duration::ZERO).unwrap();
    assert_eq!(lighting.lights()[0].position, Vec2::new(4.0, 7.0));
    let invalid = world.spawn().unwrap();
    world
        .insert(
            invalid,
            PointLight {
                radius: 0.0,
                ..light()
            },
        )
        .unwrap();
    assert!(lighting.add_world_lights(&world, Duration::ZERO).is_err());
    assert_eq!(lighting.lights().len(), 1);
}

#[test]
fn limits_flicker_and_occluders_are_validated() {
    let mut lighting = Lighting::new([0.0; 3]).unwrap();
    let mut point = light();
    point.flicker = Some(LightFlicker {
        amount: 1.0,
        frequency: 1.0,
        phase: 0.0,
    });
    lighting
        .add_light(LightSource {
            position: Vec2::ZERO,
            light: point,
            time: Duration::from_millis(250),
        })
        .unwrap();
    assert_eq!(lighting.sampled_lights().next().unwrap().2, 0.0);
    for _ in 1..MAX_POINT_LIGHTS {
        lighting
            .add_light(LightSource {
                position: Vec2::ZERO,
                light: light(),
                time: Duration::ZERO,
            })
            .unwrap();
    }
    assert!(matches!(
        lighting.add_light(LightSource {
            position: Vec2::ZERO,
            light: light(),
            time: Duration::ZERO
        }),
        Err(LightingError::Limit(_))
    ));
    assert!(
        lighting
            .add_occluder(LightOccluder {
                min: Vec2::ONE,
                max: Vec2::ZERO
            })
            .is_err()
    );
}
