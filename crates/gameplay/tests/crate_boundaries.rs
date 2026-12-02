use gameplay::{ContentId, ItemRegistry, SaveData, SaveMetadata, ScriptAction};

#[test]
fn gameplay_facade_reexports_the_implementation_types() {
    let _: ItemRegistry = engine_gameplay::ItemRegistry::new();
    let _: ContentId = engine_modding::ContentId::parse("example.item").unwrap();
    let _: ScriptAction = engine_scripting::ScriptAction::Emit {
        name: "example.event".into(),
    };
    let save: SaveData = engine_save::SaveData::new(SaveMetadata {
        name: "test".into(),
        saved_at_unix: 0,
        play_seconds: 0,
        location: "test".into(),
    });
    assert!(save.entities.is_empty());
}
