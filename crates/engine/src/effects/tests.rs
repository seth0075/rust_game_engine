use std::time::Duration;

use super::*;
use crate::{AssetManager, Camera2d, DrawOptions, RenderScene, Sprite, Texture, Vec2};

#[test]
fn emitters_load_validate_reuse_pool_and_apply_wind() {
    let mut definition = EmitterDefinition::rain();
    definition.capacity = 2;
    definition.rate = 0.0;
    definition.lifetime = [1.0; 2];
    definition.velocity_min = [0.0; 2];
    definition.velocity_max = [0.0; 2];
    definition.spawn_extent = [0.0; 2];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("emitter.toml");
    std::fs::write(&path, toml::to_string(&definition).unwrap()).unwrap();
    assert_eq!(EmitterDefinition::load(&path).unwrap(), definition);
    let mut assets = AssetManager::new(dir.path());
    let handle = assets.load::<EmitterDefinition>("emitter.toml").unwrap();
    assert_eq!(assets.get(&handle).unwrap(), &definition);
    let mut emitter = ParticleEmitter::new(definition, Vec2::ZERO, 42).unwrap();
    assert_eq!(emitter.burst(3).unwrap(), 2);
    emitter.set_wind(Vec2::new(2.0, 0.0)).unwrap();
    emitter.update(Duration::from_millis(500)).unwrap();
    assert_eq!(
        emitter.particles().next().unwrap().position,
        Vec2::new(0.25, 0.0)
    );
    let mut scene = RenderScene::default();
    emitter.draw(&mut scene, DrawOptions::default()).unwrap();
    assert_ne!(scene, RenderScene::default());
    emitter.update(Duration::from_millis(500)).unwrap();
    assert!(emitter.is_empty());
    assert_eq!(emitter.burst(1).unwrap(), 1);
}

#[test]
fn randomized_particles_are_reproducible_and_fractional_rates_accumulate() {
    let mut definition = EmitterDefinition::snow();
    definition.capacity = 10;
    definition.rate = 2.0;
    let mut a = ParticleEmitter::new(definition.clone(), Vec2::ZERO, 0).unwrap();
    let mut b = ParticleEmitter::new(definition, Vec2::ZERO, 0).unwrap();
    for _ in 0..4 {
        a.update(Duration::from_millis(250)).unwrap();
        b.update(Duration::from_millis(250)).unwrap();
    }
    assert_eq!(a.len(), 2);
    assert_eq!(
        a.particles().collect::<Vec<_>>(),
        b.particles().collect::<Vec<_>>()
    );
    assert!(a.set_wind(Vec2::splat(f32::NAN)).is_err());
}

#[test]
fn tweens_overlays_flash_shake_and_sway_have_bounded_lifetimes() {
    let mut tween = Tween::new(0.0, 1.0, Duration::from_secs(2), Easing::EaseInOut).unwrap();
    assert_eq!(tween.update(Duration::from_secs(1)), 0.5);
    assert_eq!(tween.update(Duration::from_secs(2)), 1.0);
    assert!(tween.finished());
    assert!(Easing::Linear.sample(f32::NAN).is_err());
    let mut overlay = ScreenOverlay::new(
        [0.5; 3],
        0.0,
        0.8,
        Duration::from_secs(1),
        Easing::Linear,
        10,
    )
    .unwrap();
    overlay.update(Duration::from_millis(500));
    let mut scene = RenderScene::default();
    overlay.draw(&mut scene).unwrap();
    assert_ne!(scene, RenderScene::default());
    let sprite = Sprite::new(Texture::placeholder());
    let mut flash = SpriteFlash::new([0.0, 0.5, 1.0], Duration::from_secs(1)).unwrap();
    assert_eq!(flash.apply(&sprite).tint, [0.0, 0.5, 1.0]);
    flash.update(Duration::from_secs(1));
    assert_eq!(flash.apply(&sprite).tint, sprite.tint);
    let camera = Camera2d::new([64, 64]).unwrap();
    let mut shake = CameraShake::new(2.0, 1.0, Duration::from_secs(1), 0.0).unwrap();
    assert_ne!(shake.apply(&camera).unwrap().position(), camera.position());
    shake.update(Duration::from_secs(1));
    assert_eq!(shake.apply(&camera).unwrap().position(), camera.position());
    let motion = EnvironmentalMotion {
        amplitude: Vec2::new(2.0, 1.0),
        frequency: 1.0,
        phase: 0.0,
    };
    assert_eq!(
        motion.offset(Duration::from_millis(250)).unwrap(),
        motion.amplitude
    );
}

#[test]
fn invalid_emitters_are_rejected_without_allocating() {
    let mut definition = EmitterDefinition::rain();
    definition.capacity = 0;
    assert!(ParticleEmitter::new(definition, Vec2::ZERO, 0).is_err());
    assert!(PostProcess::new([1.0; 3], 2.0, 0.0).is_err());
}

#[test]
fn floating_text_draws_until_it_expires() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("PressStart2P-Regular.ttf");
    let mut fonts = crate::Fonts::new();
    let font = fonts.load(path).unwrap();
    let mut text = FloatingText::new(
        "Hello",
        Vec2::ZERO,
        Vec2::Y,
        crate::TextStyle::new(font, 16.0),
        Duration::from_secs(1),
    )
    .unwrap();
    let mut initial = RenderScene::default();
    text.draw(&mut fonts, &mut initial, DrawOptions::default())
        .unwrap();
    assert_ne!(initial, RenderScene::default());
    text.update(Duration::from_millis(500));
    let mut halfway = RenderScene::default();
    text.draw(&mut fonts, &mut halfway, DrawOptions::default())
        .unwrap();
    assert_ne!(halfway, initial);
    text.update(Duration::from_millis(500));
    let mut expired = RenderScene::default();
    text.draw(&mut fonts, &mut expired, DrawOptions::default())
        .unwrap();
    assert!(text.finished());
    assert_eq!(expired, RenderScene::default());
}
