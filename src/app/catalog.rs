//! What Pounce looks through: the apps added in Settings, the notes added from Notes and the pages
//! of System Settings added. Also finds every installed app, for adding them.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::cmp::Ordering;
use core::ptr;

use pounce::fuzzy::{Haystack, prepare};
use pounce::notes::{Note, note_link, note_title};
use pounce::os::{file_exists, round};

use crate::defaults::{self, Key};
use crate::draw::*;
use crate::sys::appkit::*;
use crate::sys::cg::*;
use crate::sys::frameworks::*;
use crate::sys::objc::*;

#[derive(Clone)]
pub struct AppEntry {
    pub path: String,
    pub name: String,
    pub haystack: Haystack,
}

#[derive(Clone)]
pub struct NoteEntry {
    pub note: Note,
    pub link: String, // applenotes:note/…, which opens it, and its key in the order of choices
    pub haystack: Haystack,
}

impl NoteEntry {
    pub fn id(&self) -> &str {
        &self.note.id
    }

    pub fn title(&self) -> &str {
        &self.note.title
    }
}

/// A page of System Settings, which Pounce opens straight on that page.
#[derive(Clone)]
pub struct PaneEntry {
    pub id: String,    // the System Settings extension that shows it
    pub title: String, // as System Settings names it, in the user's language
    pub icon: String,  // the file whose icon System Settings shows for it
    pub haystack: Haystack,
}

impl PaneEntry {
    pub fn link(&self) -> String {
        pane_link(&self.id)
    }
}

/// Notes, which opens the notes added to Pounce.
pub const NOTES_APP: &str = "/System/Applications/Notes.app";
/// System Settings, which opens the pages added to Pounce.
pub const SYSTEM_SETTINGS_APP: &str = "/System/Applications/System Settings.app";

pub fn home() -> String {
    unsafe { rust_string(NSHomeDirectory()) }
}

/// Where Notes keeps its notes.
pub fn notes_database_path() -> String {
    let mut path = home();
    path.push_str("/Library/Group Containers/group.com.apple.notes/NoteStore.sqlite");
    path
}

/// The link that opens System Settings on a page.
pub fn pane_link(id: &str) -> String {
    let mut link = String::from("x-apple.systempreferences:");
    link.push_str(id);
    link
}

fn standardized(path: &str) -> String {
    let path = ns(path);
    unsafe { rust_string(msg![path, stringByStandardizingPath]) }
}

fn symlinks_resolved(path: &str) -> String {
    let path = ns(path);
    unsafe { rust_string(msg![path, stringByResolvingSymlinksInPath]) }
}

/// Finder's order: case aside, numbers by value.
pub fn compare_names(a: Id, b: Id) -> Ordering {
    let result: isize = unsafe { msg![a, localizedStandardCompare: b] };
    match result {
        NS_ORDERED_ASCENDING => Ordering::Less,
        NS_ORDERED_DESCENDING => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

/// Sorts by a name, in Finder's order (each name made into a string once).
pub fn sort_by_name<T>(items: &mut Vec<T>, name: impl Fn(&T) -> &str) {
    if items.len() < 2 {
        return;
    }
    let names: Vec<Obj> = items.iter().map(|item| ns(name(item))).collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| compare_names(names[a].id(), names[b].id()));
    let mut taken: Vec<Option<T>> = items.drain(..).map(Some).collect();
    items.extend(order.into_iter().filter_map(|i| taken[i].take()));
}

/// The name Finder shows, in the user's language, without ".app".
pub fn display_name(path: &str) -> String {
    unsafe {
        let path = ns(path);
        let url: Id = msg![cls!(NSURL), fileURLWithPath: path.id()];
        let mut value: Id = NIL;
        let found: bool = msg![url, getResourceValue: &raw mut value, forKey: NSURLLocalizedNameKey, error: ptr::null_mut::<Id>()];
        let mut name = if found && defaults::is_string(value) { rust_string(value) } else { rust_string(msg![url, lastPathComponent]) };
        if name.ends_with(".app") {
            name.truncate(name.len() - 4);
        }
        name
    }
}

fn entry(path: &str) -> AppEntry {
    let name = display_name(path);
    let haystack = prepare(&name);
    AppEntry { path: String::from(path), name, haystack }
}

pub struct Catalog {
    /// The added apps that exist, by name.
    pub apps: Vec<AppEntry>,
    /// The added notes, by title.
    pub notes: Vec<NoteEntry>,
    /// The added pages of System Settings, by title.
    pub panes: Vec<PaneEntry>,
    /// The pages of System Settings Pounce offers: Displays. Made when first needed.
    offered: Option<Vec<PaneEntry>>,
    /// Everything added, as saved: an app on a disk that isn't connected stays in the list for when
    /// it is.
    paths: Vec<String>,
    icons: BTreeMap<String, CFRef<CGImage>>, // by path
    installed_cache: Option<Rc<Vec<AppEntry>>>,
    real_paths: RefCell<BTreeMap<String, String>>, // path → the path with symbolic links resolved
}

impl Catalog {
    pub fn new() -> Catalog {
        Catalog {
            apps: Vec::new(),
            notes: Vec::new(),
            panes: Vec::new(),
            offered: None,
            paths: Vec::new(),
            icons: BTreeMap::new(),
            installed_cache: None,
            real_paths: RefCell::new(BTreeMap::new()),
        }
    }

    /// The saved list, tidied: anything that isn't a path is skipped (an odd value never empties
    /// the list), and one app saved under two paths (/Applications/Safari.app is a link into the
    /// system) counts once.
    pub fn load(&mut self) {
        let mut seen = BTreeSet::new();
        self.paths.clear();
        for path in defaults::strings(Key::Apps) {
            if !path.starts_with('/') {
                continue;
            }
            let standard = standardized(&path);
            if seen.insert(self.real_path(&standard)) {
                self.paths.push(standard);
            }
        }
        self.rebuild();
        self.load_notes();
        self.load_panes();
    }

    /// Checks that the added apps are where they were: an app on a disk connected later appears, a
    /// deleted one goes. A file check per app, done each time the window opens.
    pub fn refresh_if_changed(&mut self) {
        let present: BTreeSet<&str> = self.paths.iter().filter(|p| file_exists(p)).map(String::as_str).collect();
        let shown: BTreeSet<&str> = self.apps.iter().map(|a| a.path.as_str()).collect();
        if present != shown {
            self.rebuild();
        }
    }

    fn real_path(&self, path: &str) -> String {
        if let Some(real) = self.real_paths.borrow().get(path) {
            return real.clone();
        }
        let real = symlinks_resolved(path);
        self.real_paths.borrow_mut().insert(String::from(path), real.clone());
        real
    }

    fn save(&self) {
        defaults::set_strings(Key::Apps, &self.paths);
    }

    fn rebuild(&mut self) {
        self.apps = self.paths.iter().filter(|p| file_exists(p)).map(|p| entry(p)).collect();
        sort_by_name(&mut self.apps, |a| &a.name);
    }

    pub fn contains(&self, path: &str) -> bool {
        let real = self.real_path(&standardized(path));
        self.paths.iter().any(|p| self.real_path(p) == real)
    }

    pub fn add(&mut self, path: &str) {
        if self.contains(path) {
            return;
        }
        self.paths.push(standardized(path));
        self.save();
        self.rebuild();
    }

    pub fn remove(&mut self, path: &str) {
        let real = self.real_path(&standardized(path));
        let kept: Vec<String> = self.paths.iter().filter(|p| self.real_path(p) != real).cloned().collect();
        self.paths = kept;
        self.save();
        self.rebuild();
    }

    pub fn is_notes_app(&self, path: &str) -> bool {
        self.real_path(&standardized(path)) == self.real_path(NOTES_APP)
    }

    pub fn is_system_settings_app(&self, path: &str) -> bool {
        self.real_path(&standardized(path)) == self.real_path(SYSTEM_SETTINGS_APP)
    }

    // Notes

    /// The saved notes, tidied like the apps: entries that aren't a note identifier and a title are
    /// skipped.
    fn load_notes(&mut self) {
        let mut seen = BTreeSet::new();
        let mut loaded = Vec::new();
        for (id, title) in defaults::notes() {
            let (Some(id), Some(title)) = (id, title) else { continue };
            let title = note_title(&title);
            if title.is_empty() || note_link(&id).is_none() || !seen.insert(id.clone()) {
                continue;
            }
            loaded.push(Note { id, title });
        }
        self.set_notes(loaded);
    }

    fn set_notes(&mut self, list: Vec<Note>) {
        let mut notes: Vec<NoteEntry> = list
            .into_iter()
            .filter_map(|note| {
                let link = note_link(&note.id)?;
                let haystack = prepare(&note.title);
                Some(NoteEntry { note, link, haystack })
            })
            .collect();
        sort_by_name(&mut notes, |n| &n.note.title);
        self.notes = notes;
    }

    fn save_notes(&self) {
        let pairs: Vec<(&str, &str)> = self.notes.iter().map(|n| (n.id(), n.title())).collect();
        defaults::set_notes(&pairs);
    }

    pub fn contains_note(&self, id: &str) -> bool {
        self.notes.iter().any(|n| n.id() == id)
    }

    pub fn add_note(&mut self, note: Note) {
        if self.contains_note(&note.id) || note_link(&note.id).is_none() {
            return;
        }
        let mut list: Vec<Note> = self.notes.iter().map(|n| n.note.clone()).collect();
        list.push(note);
        self.set_notes(list);
        self.save_notes();
    }

    pub fn remove_note(&mut self, id: &str) {
        let list: Vec<Note> = self.notes.iter().filter(|n| n.id() != id).map(|n| n.note.clone()).collect();
        self.set_notes(list);
        self.save_notes();
    }

    /// Takes the titles Notes has now, and drops the added notes it no longer has (deleted ones).
    /// Returns whether anything changed. An empty Notes (an account turned off for a moment)
    /// changes nothing.
    pub fn update_notes(&mut self, current: &[Note]) -> bool {
        if current.is_empty() {
            return false;
        }
        let updated: Vec<Note> =
            self.notes.iter().filter_map(|entry| current.iter().find(|n| n.id == entry.note.id).cloned()).collect();
        if updated.iter().eq(self.notes.iter().map(|n| &n.note)) {
            return false;
        }
        self.set_notes(updated);
        self.save_notes();
        true
    }

    // System Settings

    /// The pages of System Settings Pounce offers.
    pub fn offered_panes(&mut self) -> &[PaneEntry] {
        self.offered.get_or_insert_with(|| alloc::vec![pane("com.apple.Displays-Settings.extension", "DisplaysExt.appex", "Displays")])
    }

    /// The saved pages that Pounce still offers. Nothing is read from System Settings unless some
    /// were added.
    fn load_panes(&mut self) {
        let saved = defaults::strings(Key::Panes);
        self.panes = if saved.is_empty() {
            Vec::new()
        } else {
            self.offered_panes().iter().filter(|p| saved.contains(&p.id)).cloned().collect()
        };
    }

    fn save_panes(&self) {
        let ids: Vec<&str> = self.panes.iter().map(|p| p.id.as_str()).collect();
        defaults::set_strings(Key::Panes, &ids);
    }

    pub fn contains_pane(&self, id: &str) -> bool {
        self.panes.iter().any(|p| p.id == id)
    }

    pub fn add_pane(&mut self, id: &str) {
        if self.contains_pane(id) {
            return;
        }
        let Some(pane) = self.offered_panes().iter().find(|p| p.id == id).cloned() else { return };
        self.panes.push(pane);
        sort_by_name(&mut self.panes, |p| &p.title);
        self.save_panes();
    }

    pub fn remove_pane(&mut self, id: &str) {
        self.panes.retain(|p| p.id != id);
        self.save_panes();
    }

    // Icons

    /// An app's icon, drawn once at `points` × `scale` into an sRGB bitmap: drawn into the list
    /// from that bitmap, it needs no colour conversion.
    pub fn icon(&mut self, path: &str, points: f64, scale: f64) -> Option<*mut CGImage> {
        let pixels = round(points * scale) as usize;
        if let Some(icon) = self.icons.get(path) {
            if unsafe { CGImageGetWidth(icon.get()) } == pixels {
                return Some(icon.get());
            }
        }
        if pixels == 0 {
            return None;
        }
        unsafe {
            let context = CGBitmapContextCreate(ptr::null_mut(), pixels, pixels, 8, 0, srgb(), CG_IMAGE_ALPHA_PREMULTIPLIED_LAST);
            if context.is_null() {
                return None;
            }
            let workspace: Id = msg![cls!(NSWorkspace), sharedWorkspace];
            let file = ns(path);
            let image: Id = msg![workspace, iconForFile: file.id()];
            call![cls!(NSGraphicsContext), saveGraphicsState];
            let graphics: Id = msg![cls!(NSGraphicsContext), graphicsContextWithCGContext: context, flipped: false];
            call![cls!(NSGraphicsContext), setCurrentContext: graphics];
            CGContextSetInterpolationQuality(context, CG_INTERPOLATION_HIGH);
            let side = pixels as f64;
            call![image, drawInRect: rect(0.0, 0.0, side, side), fromRect: ZERO_RECT, operation: NS_COMPOSITING_OPERATION_COPY, fraction: 1.0f64];
            call![cls!(NSGraphicsContext), restoreGraphicsState];
            let made = CFRef::adopt(CGBitmapContextCreateImage(context));
            CFRelease(context.cast());
            if made.is_null() {
                self.icons.remove(path);
                return None;
            }
            let image = made.get();
            self.icons.insert(String::from(path), made);
            Some(image)
        }
    }

    /// Draws the icons of the added apps and pages ahead of time, so the first search after launch
    /// is as quick as any other.
    pub fn prepare_icons(&mut self, points: f64, scale: f64) {
        let paths: Vec<String> =
            self.apps.iter().map(|a| a.path.clone()).chain(self.panes.iter().map(|p| p.icon.clone())).collect();
        for path in paths {
            let _pool = Pool::new();
            self.icon(&path, points, scale);
        }
    }

    /// Keeps only the icons of added apps and pages (Settings may have drawn many more).
    pub fn trim_icons(&mut self) {
        let keep: BTreeSet<String> =
            self.apps.iter().map(|a| a.path.clone()).chain(self.panes.iter().map(|p| p.icon.clone())).collect();
        self.icons.retain(|path, _| keep.contains(path));
    }

    // Installed apps

    /// Every app in the usual places, plus the added ones that live elsewhere, by name. Kept until
    /// `forget_installed`.
    pub fn installed(&mut self) -> Rc<Vec<AppEntry>> {
        if let Some(cache) = &self.installed_cache {
            return cache.clone();
        }
        let mut seen = BTreeSet::new();
        let mut found = Vec::new();
        let mut add = |path: &str, found: &mut Vec<AppEntry>| {
            if seen.insert(symlinks_resolved(path)) {
                found.push(entry(path));
            }
        };
        fn visit(directory: &str, depth: usize, add: &mut dyn FnMut(&str)) {
            let _pool = Pool::new();
            unsafe {
                let manager: Id = msg![cls!(NSFileManager), defaultManager];
                let folder = ns(directory);
                let names: Id = msg![manager, contentsOfDirectoryAtPath: folder.id(), error: ptr::null_mut::<Id>()];
                if names.is_null() {
                    return;
                }
                let count: usize = msg![names, count];
                for i in 0..count {
                    let name = rust_string(msg![names, objectAtIndex: i]);
                    if name.starts_with('.') {
                        continue;
                    }
                    let mut path = String::from(directory);
                    path.push('/');
                    path.push_str(&name);
                    if name.ends_with(".app") {
                        add(&path);
                    } else if depth > 0 {
                        let mut is_directory = false;
                        let child = ns(&path);
                        let exists: bool = msg![manager, fileExistsAtPath: child.id(), isDirectory: &raw mut is_directory];
                        if exists && is_directory {
                            visit(&path, depth - 1, add);
                        }
                    }
                }
            }
        }
        let mut user_applications = home();
        user_applications.push_str("/Applications");
        for root in ["/Applications", "/System/Applications", &user_applications, "/System/Library/CoreServices/Applications"] {
            visit(root, 1, &mut |path| add(path, &mut found));
        }
        let finder = "/System/Library/CoreServices/Finder.app";
        if file_exists(finder) {
            add(finder, &mut found);
        }
        for app in &self.apps {
            add(&app.path, &mut found);
        }
        sort_by_name(&mut found, |a| &a.name);
        let found = Rc::new(found);
        self.installed_cache = Some(found.clone());
        found
    }

    pub fn forget_installed(&mut self) {
        self.installed_cache = None;
    }
}

/// A page as System Settings shows it in its sidebar: the name and icon of the extension that makes
/// it up.
fn pane(id: &str, file: &str, name: &str) -> PaneEntry {
    let mut path = String::from("/System/Library/ExtensionKit/Extensions/");
    path.push_str(file);
    let title = localized_name(&path).unwrap_or_else(|| String::from(name));
    let icon = if file_exists(&path) { path } else { String::from(SYSTEM_SETTINGS_APP) };
    let haystack = prepare(&title);
    PaneEntry { id: String::from(id), title, icon, haystack }
}

/// The name an extension's Info.plist gives it, in the user's language (System Settings' own pages
/// keep their names in a table of every language). The languages are named: left to itself,
/// Foundation would pick the one Pounce speaks, English.
fn localized_name(path: &str) -> Option<String> {
    let _pool = Pool::new();
    unsafe {
        let mut file = String::from(path);
        file.push_str("/Contents/Resources/InfoPlist.loctable");
        let file = ns(&file);
        let data: Id = msg![cls!(NSData), dataWithContentsOfFile: file.id()];
        if data.is_null() {
            return None;
        }
        let tables: Id = msg![
            cls!(NSPropertyListSerialization),
            propertyListWithData: data,
            options: 0usize,
            format: ptr::null_mut::<usize>(),
            error: ptr::null_mut::<Id>()
        ];
        // Like a cast to [String: [String: Any]]: every key a string, every table a dictionary of
        // strings to anything.
        let is_dictionary: bool = !tables.is_null() && msg![tables, isKindOfClass: cls!(NSDictionary)];
        if !is_dictionary {
            return None;
        }
        let languages: Id = msg![tables, allKeys];
        let count: usize = msg![languages, count];
        for i in 0..count {
            let language: Id = msg![languages, objectAtIndex: i];
            let table: Id = msg![tables, objectForKey: language];
            let is_table: bool = !table.is_null() && msg![table, isKindOfClass: cls!(NSDictionary)];
            if !defaults::is_string(language) || !is_table {
                return None;
            }
            let keys: Id = msg![table, allKeys];
            let key_count: usize = msg![keys, count];
            if !(0..key_count).all(|k| defaults::is_string(msg![keys, objectAtIndex: k])) {
                return None;
            }
        }
        let preferences: Id = msg![cls!(NSLocale), preferredLanguages];
        let preferred: Id = msg![cls!(NSBundle), preferredLocalizationsFromArray: languages, forPreferences: preferences];
        let preferred_count: usize = if preferred.is_null() { 0 } else { msg![preferred, count] };
        let candidates = (0..preferred_count).map(|i| -> Id { msg![preferred, objectAtIndex: i] }).chain(core::iter::once(nsstr!("en")));
        for language in candidates {
            let table: Id = msg![tables, objectForKey: language];
            if table.is_null() {
                continue;
            }
            let name: Id = msg![table, objectForKey: nsstr!("CFBundleDisplayName")];
            if defaults::is_string(name) {
                let name = rust_string(name);
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
        None
    }
}
