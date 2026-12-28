//! The scenes with a provider that has folders, which shows whether
//! anything of Gmail's leaked into the engine.

mod scenes;

use std::sync::Arc;

use mailroom_engine::{
    Store,
    standin::{Folders, World},
};
use olo_sync::Mutex;
use scenes::Desk;

fn desk(address: &str) -> Desk {
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let now = scenes::now();
    // (Every test has the same clock. It is set before any of them asks.)
    mailroom_engine::clock::set(&now);
    let world = Arc::new(Mutex::new(World::new("ordinary", &now)));
    let api = Arc::new(Folders::new(world.clone(), address));
    let (a, l, c) = (api.clone(), api.clone(), api.clone());
    Desk {
        store: Store::open(&folder.path().join("copy"), address).unwrap(),
        api: Box::new(api),
        world: Box::new(move |f| f(&mut world.lock().unwrap())),
        fault: Box::new(move |f| a.faults.lock().unwrap().push(f)),
        lost: Box::new(move |w| l.lost.lock().unwrap().push((format!("{w}_draft"), true))),
        cut: Box::new(move || c.lost.lock().unwrap().push(("send_draft".into(), false))),
        names: Box::new(scenes::numbers),
        now,
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder)],
    }
}

scenes!(desk);
