//! The macOS menu bar. winit makes the app's own menu (About, Hide, Quit); this adds to it and
//! puts the player's menus next to it.

use std::sync::Mutex;

use objc2::{
    ffi::class_addMethod,
    rc::Retained,
    runtime::{AnyObject, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSString};

use crate::dialogs::{Cmd, Item};

/// What the items do: the tag of an item is its place here
static COMMANDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
/// Chosen items the app has not handled yet, and whether a shortcut chose them
static CHOSEN: Mutex<Vec<(Cmd, bool)>> = Mutex::new(Vec::new());

pub fn take_chosen() -> Vec<(Cmd, bool)> {
    std::mem::take(&mut *CHOSEN.lock().unwrap())
}

fn tag(cmd: Cmd) -> isize {
    let mut all = COMMANDS.lock().unwrap();
    let at = all.iter().position(|c| *c == cmd).unwrap_or_else(|| {
        all.push(cmd);
        all.len() - 1
    });
    at as isize
}

extern "C" fn choose(_this: &AnyObject, _sel: Sel, item: &NSMenuItem) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: plain getters; isARepeat is only read from a key event, where it is valid.
    let (tag, by_key, repeat) = unsafe {
        let key = NSApplication::sharedApplication(mtm).currentEvent().filter(|e| e.r#type() == NSEventType::KeyDown);
        (item.tag(), key.is_some(), key.is_some_and(|e| e.isARepeat()))
    };
    if repeat {
        return;
    }
    if let Some(cmd) = COMMANDS.lock().unwrap().get(tag as usize) {
        CHOSEN.lock().unwrap().push((*cmd, by_key));
    }
}

pub struct MenuBar {
    mtm: MainThreadMarker,
    bar: Retained<NSMenu>,
    target: Retained<AnyObject>,
    /// what the menus show now
    shown: Vec<(&'static str, Vec<Item>)>,
}

impl MenuBar {
    pub fn new() -> Option<MenuBar> {
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: winit's delegate lives as long as the app; the method gets the signature it is declared with.
        let (bar, target) = unsafe {
            let bar = app.mainMenu()?;
            let target: Retained<AnyObject> = Retained::cast(app.delegate()?);
            let imp: Imp = std::mem::transmute(choose as extern "C" fn(&AnyObject, Sel, &NSMenuItem));
            class_addMethod(target.class() as *const _ as *mut _, sel!(mormiampChoose:).as_ptr(), Some(imp), c"v@:@".as_ptr());
            (bar, target)
        };
        let me = MenuBar { mtm, bar, target, shown: Vec::new() };
        // SAFETY: indexes are within the menu.
        unsafe {
            let own = me.bar.itemAtIndex(0)?.submenu()?;
            for i in 0..own.numberOfItems() {
                // winit names the items after the executable
                if let Some(item) = own.itemAtIndex(i) {
                    item.setTitle(&NSString::from_str(&item.title().to_string().replace("mormiamp", "mormiAmp")));
                }
            }
            // below About
            own.insertItem_atIndex(&me.item(&Item::new("Check for Updates...", Cmd::CheckUpdates)), 1);
            own.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 2);
            own.insertItem_atIndex(&me.item(&Item::new("Preferences...", Cmd::Preferences).hint("Ctrl+,")), 3);
        }
        Some(me)
    }

    /// Shows `menus`. Items keep their place unless the menu itself changed, so an open menu stays usable.
    pub fn update(&mut self, menus: Vec<(&'static str, Vec<Item>)>) {
        if menus == self.shown {
            return;
        }
        for (i, (name, items)) in menus.iter().enumerate() {
            // item 0 is the app's own menu
            let at = i as isize + 1;
            // SAFETY: plain calls; the index is checked by itemAtIndex's caller, numberOfItems.
            let have = unsafe { if at < self.bar.numberOfItems() { self.bar.itemAtIndex(at).and_then(|m| m.submenu()) } else { None } };
            match (have, self.shown.get(i)) {
                (Some(menu), Some((_, old))) if same_shape(old, items) => sync(&menu, old, items),
                (Some(menu), _) => {
                    unsafe { menu.removeAllItems() };
                    self.fill(&menu, items);
                }
                (None, _) => {
                    let menu = self.menu(name, items);
                    let top = NSMenuItem::new(self.mtm);
                    top.setSubmenu(Some(&menu));
                    self.bar.addItem(&top);
                }
            }
        }
        self.shown = menus;
    }

    fn menu(&self, title: &str, items: &[Item]) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm);
        unsafe { menu.setTitle(&NSString::from_str(title)) };
        self.fill(&menu, items);
        menu
    }

    fn fill(&self, menu: &NSMenu, items: &[Item]) {
        for i in items {
            menu.addItem(&self.item(i));
        }
    }

    fn item(&self, i: &Item) -> Retained<NSMenuItem> {
        if i.is_sep() {
            return NSMenuItem::separatorItem(self.mtm);
        }
        // only the Ctrl shortcuts: plain letters would be taken from text fields
        let key = i.hint.strip_prefix("Ctrl+").filter(|k| k.len() == 1).unwrap_or("").to_lowercase();
        let action = i.cmd.map(|_| sel!(mormiampChoose:));
        // SAFETY: the target has the action's method, added in `new`, and outlives the menu.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(self.mtm.alloc(), &NSString::from_str(&i.label), action, &NSString::from_str(&key));
            item.setKeyEquivalentModifierMask(NSEventModifierFlags::NSEventModifierFlagCommand);
            if let Some(cmd) = i.cmd {
                item.setTarget(Some(&self.target));
                item.setTag(tag(cmd));
            }
            item.setState(i.checked as isize);
            if !i.sub.is_empty() {
                item.setSubmenu(Some(&self.menu(&i.label, &i.sub)));
            }
            item
        }
    }
}

/// The same items, apart from the check marks
fn same_shape(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.label == b.label && a.cmd == b.cmd && same_shape(&a.sub, &b.sub))
}

/// Moves the check marks from how they are in `old` to how they are in `new`
fn sync(menu: &NSMenu, old: &[Item], new: &[Item]) {
    for (i, (o, n)) in old.iter().zip(new).enumerate() {
        if o == n {
            continue;
        }
        // SAFETY: the menu was filled from items of this shape.
        let Some(item) = (unsafe { menu.itemAtIndex(i as isize) }) else { continue };
        unsafe { item.setState(n.checked as isize) };
        if let Some(sub) = unsafe { item.submenu() } {
            sync(&sub, &o.sub, &n.sub);
        }
    }
}
