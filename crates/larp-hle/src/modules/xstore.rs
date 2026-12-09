//! XStore as an offline console answers it: the game's own licence is
//! local and active (a full, owned game); an add-on the user declares they
//! own (`owned_addons` in the settings file or `options.ini`, or CNF-Larp's
//! `LARP_OWNED`) answers with a valid licence, and every other one does
//! not; what needs the store service (catalog, consumables, purchase and
//! update pages, collection ids, update checks) fails with the documented
//! store network error.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::sync::Mutex;

use super::xasync::{self, AsyncBlock, E_ILLEGAL_METHOD_CALL};
use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, Object, S_OK, add_ref, missing, put, put_string, text, token,
};
use super::xpackage;
use crate::runtime;

pub const PROVIDER: Guid = Guid::new(
    0x0dd1_12ac,
    0x7c24,
    0x448c,
    [0xb9, 0x2b, 0x39, 0x60, 0xfb, 0x5b, 0xd3, 0x0c],
);
/// As the title (2026) asks for it; every slot it calls takes
/// the public API's arguments in the 2020 order.
pub const IID_2026: Guid = Guid::new(
    0xb09d_803c,
    0x2414,
    0x4a05,
    [0x82, 0xc6, 0x66, 0xdf, 0xdc, 0x9e, 0x9a, 0x44],
);
/// The same table extended by durables licensing (0x238, 0x240).
pub const DURABLES_IID: Guid = Guid::new(
    0x2d42_fea5,
    0xe71d,
    0x4b76,
    [0x97, 0xcd, 0xc5, 0x0a, 0xfb, 0xb3, 0xae, 0x5d],
);

pub static OBJECT: Object = Object::new("store", &VTABLE);
pub const INTERFACES: &[Interface] = &[
    (PROVIDER, IID_2026, &OBJECT),
    (PROVIDER, DURABLES_IID, &OBJECT),
];

/// The documented "failed to communicate with the store network".
pub const NETWORK_ERROR: HRESULT = 0x8924_5301_u32 as i32;

type This = *const Object;
type Handle = *const c_void;

/// Contexts and product queries hold nothing (queries are always empty),
/// so their handles are fixed addresses. A licence handle says whether it
/// is valid by which address it is.
static CONTEXT: u8 = 0;
static QUERY: u8 = 0;
static VALID: u8 = 0;
static INVALID: u8 = 0;
fn handle(of: &'static u8) -> Handle {
    (of as *const u8).cast()
}

/// Identifies our calls on a block: one per result shape.
static FAILED: u8 = 0;
static QUERY_CALL: u8 = 0;
static LICENSE_CALL: u8 = 0;
static GAME_LICENSE: u8 = 0;

fn offline(block: *mut AsyncBlock, what: &str) -> HRESULT {
    tracing::debug!(what, "store call: offline");
    xasync::finished(block, (&raw const FAILED).cast(), NETWORK_ERROR)
}
/// The result functions of calls that failed: their status.
extern "system" fn status(_: This, block: *mut AsyncBlock) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}

extern "system" fn create_context(_: This, _user: *const c_void, out: *mut Handle) -> HRESULT {
    put(out, handle(&CONTEXT))
}
extern "system" fn close(_: This, _: Handle) {}

extern "system" fn associated_products_async(
    _: This,
    _: Handle,
    _kinds: u32,
    _per_page: u32,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "associated products")
}

/// The user owns no add-ons: an empty query.
///
/// The product list a query would hand out is the store's catalogue
/// (`associated products` fails offline), so nothing is listed; an add-on
/// the user declares is answered where the title asks about it by its
/// store id ([`license_for_durables_async`]).
extern "system" fn entitled_products_async(
    _: This,
    _: Handle,
    _kinds: u32,
    _per_page: u32,
    block: *mut AsyncBlock,
) -> HRESULT {
    xasync::finished_with(
        block,
        (&raw const QUERY_CALL).cast(),
        Ok(xasync::bytes(handle(&QUERY))),
    )
}
extern "system" fn query_result(_: This, block: *mut AsyncBlock, out: *mut Handle) -> HRESULT {
    xasync::result(block, (&raw const QUERY_CALL).cast(), out)
}
/// Empty, so the callback never runs.
extern "system" fn enumerate_products(
    _: This,
    _: Handle,
    _: *mut c_void,
    _: *const c_void,
) -> HRESULT {
    S_OK
}
extern "system" fn has_more_pages(_: This, _: Handle) -> bool {
    false
}
/// There is no next page to ask for.
extern "system" fn next_page_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    xasync::finished(block, (&raw const QUERY_CALL).cast(), E_ILLEGAL_METHOD_CALL)
}

fn license_for(owned: bool, block: *mut AsyncBlock) -> HRESULT {
    let license = handle(if owned { &VALID } else { &INVALID });
    xasync::finished_with(
        block,
        (&raw const LICENSE_CALL).cast(),
        Ok(xasync::bytes(license)),
    )
}
/// Only the game's own package is installed, so only its licence is valid.
extern "system" fn license_for_package_async(
    _: This,
    _: Handle,
    package: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    let ours = text(package).is_some_and(|p| p == xpackage::identifier());
    license_for(ours, block)
}
/// The startup option used by the local GTA+ membership hooks. This does not
/// change XStore catalogue results or durable licences.
pub fn gta_plus_enabled() -> bool {
    let environment = std::env::var("LARP_GTA_PLUS").ok();
    let settings = crate::settings::layer_value(&runtime::title().settings_file(), "gta_plus");
    let package = crate::settings::layer_value(&options_ini(), "gta_plus");
    gta_plus_setting(
        environment.as_deref(),
        settings.as_deref(),
        package.as_deref(),
    )
}

/// Explicit environment values win, then a non-default settings value, then
/// options.ini. Empty values fall through; unset/default and unknown words are off.
fn gta_plus_setting(
    environment: Option<&str>,
    settings: Option<&str>,
    package: Option<&str>,
) -> bool {
    let environment = environment.filter(|value| !value.trim().is_empty());
    let configured = [settings, package]
        .into_iter()
        .flatten()
        .find(|value| !value.trim().is_empty() && !value.trim().eq_ignore_ascii_case("default"));
    matches!(
        environment
            .or(configured)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "on" | "true" | "yes"
    )
}

/// An add-on's store id as the store writes it: 12 characters of upper
/// case and digits, the shape every Xbox product id has (`9PN4LLBR8RCH`).
/// Anything else names no product to a store, so it is not matched.
pub fn is_store_id(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// An add-on's store id as a licence asks for it: trimmed and in upper
/// case, which is how the store writes them.
fn normalize_store_id(id: &str) -> String {
    id.trim().to_ascii_uppercase()
}

/// Splits a value into store ids: separated by commas, spaces, semicolons
/// or newlines (so a list may be wrapped over several lines). Anything
/// that is not one ([`is_store_id`]) is left out and said, so a typo is
/// not silently taken for an add-on nobody owns.
fn parse_store_ids(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in value.split([',', ';', ' ', '\t', '\r', '\n']) {
        let id = normalize_store_id(word);
        if id.is_empty() {
            continue;
        }
        if !is_store_id(&id) {
            tracing::warn!(
                store_id = %id,
                "store: an owned add-on is not a 12-character product id, not used"
            );
            continue;
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// The add-ons the user declares, for the start's summary line: the ids
/// the store will answer yes for this run, read once ([`declared_ids`]).
/// A declaration, not a checked purchase (see [`declared_ids`]).
pub fn declared_addons() -> Vec<String> {
    declared_ids()
}

/// A settings value as the ids it names: `default` (the file's own) and
/// `none` and `off` name none, as on every layer key.
fn value_ids(value: &str) -> Vec<String> {
    let v = value.trim();
    let none = ["default", "none", "off"];
    if v.is_empty() || none.iter().any(|n| v.eq_ignore_ascii_case(n)) {
        return Vec::new();
    }
    parse_store_ids(v)
}

/// The add-ons the user declares they own, as the layer's own key
/// `owned_addons` in the settings file (`larp_hle::settings`, under
/// `[layer]`) or in the package's `options.ini` (the launchers' file, beside
/// `game-dir.txt`), and CNF-Larp's `LARP_OWNED` variable.
///
/// This is a declaration, not a verified purchase: an offline layer has no
/// way to reach the store or an account, so nothing here can confirm that an
/// add-on was bought. What the list does is answer the title's add-on
/// licence questions for the product ids it names and refuse every other
/// one, which is what CNF-Larp's `LARP_OWNED` did, moved into the settings
/// the layer already reads. Unset or empty, the answer is the same as
/// before: no add-on is owned.
fn declared_ids() -> Vec<String> {
    static DECLARED: Mutex<Option<Vec<String>>> = Mutex::new(None);
    let mut guard = DECLARED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ids) = guard.as_ref() {
        return ids.clone();
    }
    let ids = load_declared_ids();
    *guard = Some(ids.clone());
    ids
}

/// [`declared_ids`] as the three places have them: the settings file, the
/// package's `options.ini` and CNF-Larp's variable, put together, so a list
/// may be kept in whichever of them the user already writes and a list
/// copied from CNF-Larp keeps working. A title that declares an add-on
/// nowhere is answered as before.
fn load_declared_ids() -> Vec<String> {
    let settings = crate::runtime::title().settings_file();
    let ini = options_ini();
    let mut from: Vec<(&str, String)> = Vec::new();
    for (name, path) in [("settings file", settings), ("options.ini", ini)] {
        if let Some(value) = crate::settings::layer_value(&path, "owned_addons") {
            from.push((name, value));
        }
    }
    if let Ok(value) = std::env::var("LARP_OWNED")
        && !value.trim().is_empty()
    {
        from.push(("LARP_OWNED", value));
    }
    let mut ids: Vec<String> = Vec::new();
    for (name, value) in from {
        let found = value_ids(&value);
        if found.is_empty() {
            continue;
        }
        tracing::info!(
            declared = ?found,
            from = name,
            "store: add-ons the user declares they own (a declaration, not a checked purchase)"
        );
        for id in found {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    if ids.is_empty() {
        tracing::info!(
            "store: no add-ons declared (owned_addons in the settings file or options.ini, \
             or LARP_OWNED)"
        );
    }
    ids
}

/// The package's `options.ini`: in the folder the launchers keep it in
/// (`Larp\options.ini` for `Larp\bin\larp.exe`), else beside the executable
/// and in the working directory. The first one there is used.
fn options_ini() -> PathBuf {
    let mut places: Vec<PathBuf> = Vec::new();
    let exe = std::env::current_exe().ok();
    if let Some(bin) = exe.as_deref().and_then(std::path::Path::parent) {
        if let Some(root) = bin.parent() {
            places.push(root.join("options.ini"));
        }
        places.push(bin.join("options.ini"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        places.push(cwd.join("options.ini"));
    }
    places
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .unwrap_or_else(|| PathBuf::from("options.ini"))
}

/// Whether an add-on's licence is granted: the store id must be one
/// ([`is_store_id`]), and the user must have declared it
/// ([`declared_ids`]). Nothing is granted by pattern or to every id asked.
fn granted(id: &str, declared: &[String]) -> bool {
    let id = normalize_store_id(id);
    is_store_id(&id) && declared.contains(&id)
}

/// Whether the user declares `id` (a durable's store id) as owned. A test
/// may put its own list in place of the files'
/// ([`tests::declaring`]).
fn declared(id: &str) -> bool {
    #[cfg(test)]
    if let Some(list) = addon_tests::injected() {
        return granted(id, &list);
    }
    granted(id, &declared_ids())
}

/// The ids a title asked about, said once each with the answer, so what a
/// build asks for can be read from the log and declared.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn say_once(id: &str, valid: bool) {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.iter().any(|a| a == id) {
        return;
    }
    asked.push(id.to_owned());
    tracing::info!(
        store_id = %id,
        owned = valid,
        "store: add-on licence asked (owned_addons names the ones to grant)"
    );
}

/// A durable's licence is valid if the user declares they own it
/// ([`declared`]); every other id, an unknown one and one that is no product
/// id included, gets an invalid licence. The answers never change during a
/// run, so a block is answered the same way every time it is asked, and
/// concurrent asks share the list.
extern "system" fn license_for_durables_async(
    _: This,
    _: Handle,
    store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    let id = normalize_store_id(&text(store_id).unwrap_or_default());
    let valid = declared(&id);
    say_once(&id, valid);
    license_for(valid, block)
}
extern "system" fn license_result(_: This, block: *mut AsyncBlock, out: *mut Handle) -> HRESULT {
    xasync::result(block, (&raw const LICENSE_CALL).cast(), out)
}
extern "system" fn is_license_valid(_: This, license: Handle) -> bool {
    license == handle(&VALID)
}

/// The game licence, as the public API lays it out (`XStoreGameLicense`).
/// Padding between fields is explicit so every byte in the struct is
/// initialized before `xasync::bytes` reads it as `&[u8]`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct GameLicense {
    pub sku_store_id: [u8; 18],
    pub is_active: bool,
    pub is_trial_owned_by_this_user: bool,
    pub is_disc_license: bool,
    pub is_trial: bool,
    _pad0: [u8; 2],
    pub trial_seconds_remaining: u32,
    pub trial_unique_id: [u8; 64],
    _pad1: [u8; 4],
    pub expiration: i64,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<GameLicense>() == 104);
    assert!(offset_of!(GameLicense, sku_store_id) == 0);
    assert!(offset_of!(GameLicense, is_active) == 18);
    assert!(offset_of!(GameLicense, is_trial_owned_by_this_user) == 19);
    assert!(offset_of!(GameLicense, is_disc_license) == 20);
    assert!(offset_of!(GameLicense, is_trial) == 21);
    assert!(offset_of!(GameLicense, _pad0) == 22);
    assert!(offset_of!(GameLicense, trial_seconds_remaining) == 24);
    assert!(offset_of!(GameLicense, trial_unique_id) == 28);
    assert!(offset_of!(GameLicense, _pad1) == 92);
    assert!(offset_of!(GameLicense, expiration) == 96);
    assert!(
        size_of::<[u8; 18]>()
            + 4 * size_of::<bool>()
            + size_of::<[u8; 2]>()
            + size_of::<u32>()
            + size_of::<[u8; 64]>()
            + size_of::<[u8; 4]>()
            + size_of::<i64>()
            == size_of::<GameLicense>()
    );
};

// SAFETY: `GameLicense` is `#[repr(C)]` and the assertions above verify that
// its fields (including `_pad0` and `_pad1`) cover all 104 bytes with no
// implicit padding.
unsafe impl xasync::FlatBytes for GameLicense {}

/// A full, active licence for the game's SKU (`<store id>/0010`, the
/// store's first SKU), not a trial, without expiry.
fn game_license() -> GameLicense {
    let mut sku = [0u8; 18];
    let id = format!("{}/0010", runtime::title().store_id);
    let len = id.len().min(sku.len() - 1);
    sku[..len].copy_from_slice(&id.as_bytes()[..len]);
    GameLicense {
        sku_store_id: sku,
        is_active: true,
        is_trial_owned_by_this_user: false,
        is_disc_license: false,
        is_trial: false,
        _pad0: [0; 2],
        trial_seconds_remaining: 0,
        trial_unique_id: [0; 64],
        _pad1: [0; 4],
        expiration: 0,
    }
}

extern "system" fn game_license_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    let license = xasync::bytes(game_license());
    xasync::finished_with(block, (&raw const GAME_LICENSE).cast(), Ok(license))
}
extern "system" fn game_license_result(
    _: This,
    block: *mut AsyncBlock,
    out: *mut GameLicense,
) -> HRESULT {
    xasync::result(block, (&raw const GAME_LICENSE).cast(), out)
}

extern "system" fn consumable_balance_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "consumable balance")
}
extern "system" fn report_fulfillment_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    _quantity: u32,
    _tracking_id: *const c_void,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "consumable fulfillment")
}
/// Collections and purchase ids alike.
extern "system" fn user_id_async(
    _: This,
    _: Handle,
    _ticket: *const c_char,
    _publisher_user_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "user store id")
}
extern "system" fn size_status(_: This, block: *mut AsyncBlock, _out: *mut usize) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn string_status(
    _: This,
    block: *mut AsyncBlock,
    _: usize,
    _: *mut c_char,
) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn count_status(_: This, block: *mut AsyncBlock, _out: *mut u32) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn array_status(
    _: This,
    block: *mut AsyncBlock,
    _: u32,
    _: *mut c_void,
) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}

extern "system" fn purchase_ui_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    _name: *const c_char,
    _json: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "purchase page")
}
extern "system" fn product_page_ui_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "product page")
}
extern "system" fn redeem_ui_async(
    _: This,
    _: Handle,
    _token: *const c_char,
    _allowed: *const *const c_char,
    _allowed_count: usize,
    _disallow_csv: bool,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "redeem page")
}
extern "system" fn updates_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    offline(block, "update check")
}
/// Installing updates or packages by id alike.
extern "system" fn install_async(
    _: This,
    _: Handle,
    _ids: *const *const c_char,
    _count: usize,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "package download")
}

/// The game's own store id maps to its installation; nothing else is
/// installed.
extern "system" fn package_identifier(
    _: This,
    store_id: *const c_char,
    size: usize,
    buffer: *mut u8,
) -> HRESULT {
    let title = runtime::title();
    match text(store_id) {
        Some(id) if !title.store_id.is_empty() && id == title.store_id => {
            put_string(&xpackage::identifier(), size, buffer, std::ptr::null_mut())
        }
        _ => xpackage::NO_PACKAGE,
    }
}

/// Licences never change offline, so these callbacks never run.
extern "system" fn register(
    _: This,
    _: Handle,
    _queue: *const c_void,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    put(out, token())
}
extern "system" fn unregister(_: This, _: Handle, _token: u64, _wait: bool) -> bool {
    true
}

static VTABLE: Methods<76> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    create_context as *const (),             // 0x18
    close as *const (),                      // 0x20
    associated_products_async as *const (),  // 0x28
    query_result as *const (),               // 0x30
    missing::<7> as *const (),               // 0x38 products by id
    missing::<8> as *const (),               // 0x40
    entitled_products_async as *const (),    // 0x48
    query_result as *const (),               // 0x50
    missing::<11> as *const (),              // 0x58 product for the game
    missing::<12> as *const (),              // 0x60
    missing::<13> as *const (),              // 0x68 product for a package
    missing::<14> as *const (),              // 0x70
    enumerate_products as *const (),         // 0x78
    has_more_pages as *const (),             // 0x80
    next_page_async as *const (),            // 0x88
    query_result as *const (),               // 0x90
    close as *const (),                      // 0x98 a product query
    license_for_package_async as *const (),  // 0xa0
    license_result as *const (),             // 0xa8
    is_license_valid as *const (),           // 0xb0
    close as *const (),                      // 0xb8 a licence
    missing::<24> as *const (),              // 0xc0 can acquire for store id
    missing::<25> as *const (),              // 0xc8
    missing::<26> as *const (),              // 0xd0 can acquire for package
    missing::<27> as *const (),              // 0xd8
    game_license_async as *const (),         // 0xe0
    game_license_result as *const (),        // 0xe8
    missing::<30> as *const (),              // 0xf0 add-on licences
    missing::<31> as *const (),              // 0xf8
    missing::<32> as *const (),              // 0x100
    consumable_balance_async as *const (),   // 0x108
    status as *const (),                     // 0x110
    report_fulfillment_async as *const (),   // 0x118
    missing::<36> as *const (),              // 0x120
    user_id_async as *const (),              // 0x128 collections id
    size_status as *const (),                // 0x130
    string_status as *const (),              // 0x138
    user_id_async as *const (),              // 0x140 purchase id
    size_status as *const (),                // 0x148
    string_status as *const (),              // 0x150
    missing::<43> as *const (),              // 0x158 licence token
    missing::<44> as *const (),              // 0x160
    missing::<45> as *const (),              // 0x168
    missing::<46> as *const (),              // 0x170
    missing::<47> as *const (),              // 0x178
    missing::<48> as *const (),              // 0x180
    purchase_ui_async as *const (),          // 0x188
    missing::<50> as *const (),              // 0x190
    missing::<51> as *const (),              // 0x198 rate and review
    missing::<52> as *const (),              // 0x1a0
    redeem_ui_async as *const (),            // 0x1a8
    missing::<54> as *const (),              // 0x1b0
    updates_async as *const (),              // 0x1b8
    count_status as *const (),               // 0x1c0
    array_status as *const (),               // 0x1c8
    missing::<58> as *const (),              // 0x1d0 download updates
    missing::<59> as *const (),              // 0x1d8
    install_async as *const (),              // 0x1e0 updates
    status as *const (),                     // 0x1e8
    install_async as *const (),              // 0x1f0 packages by store id
    count_status as *const (),               // 0x1f8
    array_status as *const (),               // 0x200
    package_identifier as *const (),         // 0x208
    register as *const (),                   // 0x210 game licence changed
    unregister as *const (),                 // 0x218
    register as *const (),                   // 0x220 package licence lost
    unregister as *const (),                 // 0x228
    missing::<70> as *const (),              // 0x230
    license_for_durables_async as *const (), // 0x238
    license_result as *const (),             // 0x240
    missing::<73> as *const (),              // 0x248 associated products page
    missing::<74> as *const (),              // 0x250
    product_page_ui_async as *const (),      // 0x258
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_license_bytes_have_zeroed_padding_and_round_trip() {
        let raw = xasync::bytes(game_license());
        assert_eq!(raw.len(), size_of::<GameLicense>());
        assert_eq!(raw[18], 1); // is_active
        assert_eq!(&raw[19..22], &[0, 0, 0]);
        assert_eq!(&raw[22..24], &[0, 0]); // _pad0
        assert_eq!(&raw[92..96], &[0, 0, 0, 0]); // _pad1

        // Verify the async/result round-trip writes a valid active GameLicense.
        let mut block = xasync::AsyncBlock {
            queue: std::ptr::null_mut(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        };
        assert_eq!(game_license_async(std::ptr::null(), std::ptr::null_mut(), &mut block), 0);
        let mut out = std::mem::MaybeUninit::<GameLicense>::zeroed();
        assert_eq!(
            game_license_result(std::ptr::null(), &mut block, out.as_mut_ptr()),
            0
        );
        // SAFETY: `game_license_result` returned `S_OK` and initialized `out`.
        let out = unsafe { out.assume_init() };
        assert!(out.is_active);
        assert!(!out.is_trial);
        assert_eq!(out._pad0, [0; 2]);
        assert_eq!(out._pad1, [0; 4]);
    }
}

#[cfg(test)]
mod gta_plus_setting_tests {
    use super::gta_plus_setting;

    #[test]
    fn membership_override_is_off_unless_explicitly_enabled() {
        for value in [
            None,
            Some(""),
            Some("default"),
            Some("off"),
            Some("0"),
            Some("maybe"),
        ] {
            assert!(!gta_plus_setting(None, value, None), "{value:?}");
        }
        for value in ["1", "on", "TRUE", " yes "] {
            assert!(gta_plus_setting(None, Some(value), None), "{value:?}");
        }
    }

    #[test]
    fn environment_and_settings_have_the_documented_precedence() {
        assert!(!gta_plus_setting(Some("0"), Some("on"), Some("on")));
        assert!(gta_plus_setting(Some("1"), Some("off"), Some("off")));
        assert!(!gta_plus_setting(None, Some("off"), Some("on")));
        assert!(gta_plus_setting(None, Some("on"), Some("off")));
        assert!(!gta_plus_setting(Some("default"), Some("on"), Some("on")));
    }

    #[test]
    fn empty_and_default_settings_fall_back_to_package_options() {
        assert!(gta_plus_setting(Some(" "), Some("default"), Some("on")));
        assert!(gta_plus_setting(None, None, Some("true")));
        assert!(!gta_plus_setting(None, Some("default"), Some("default")));
    }
}

#[cfg(test)]
mod addon_tests {
    use super::*;
    use std::sync::Barrier;

    /// A list of add-ons put in place of the files' for one test, so it
    /// does not read the machine's settings, and so tests do not race each
    /// other on the process's list.
    static INJECTED: Mutex<Option<Vec<String>>> = Mutex::new(None);

    /// One test at a time: each puts its own list in [`INJECTED`], and two
    /// at once would answer with each other's.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// The list [`declared`] goes by while a test runs.
    pub(super) fn injected() -> Option<Vec<String>> {
        INJECTED.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A test's own list of declared add-ons, put in place for the
    /// lifetime of `f`; taken out afterwards. The list is the whole answer
    /// meanwhile (no test may run with the machine's own settings), and one
    /// test's list is not seen by another.
    fn declaring<T>(ids: &[&str], f: impl FnOnce() -> T) -> T {
        let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let list: Vec<String> = ids.iter().map(|s| normalize_store_id(s)).collect();
        *INJECTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
        let out = f();
        *INJECTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
        out
    }

    /// A block for an async call, on the process queue (none: a null queue
    /// handle).
    fn block() -> Box<AsyncBlock> {
        Box::new(AsyncBlock {
            queue: std::ptr::null(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        })
    }

    /// Asks the store's durable licence for `id`, as a title does, and
    /// returns whether the licence is valid.
    fn ask(id: &str) -> bool {
        let mut b = block();
        let c = std::ffi::CString::new(id).unwrap();
        let this = std::ptr::null();
        assert_eq!(license_for_durables_async(this, std::ptr::null(), c.as_ptr(), &mut *b), S_OK);
        assert_eq!(xasync::XAsyncGetStatus(&mut *b, true), S_OK);
        let mut license: Handle = std::ptr::null();
        assert_eq!(license_result(this, &mut *b, &mut license), S_OK);
        let valid = is_license_valid(this, license);
        // Close the licence as the title does (`close` is a no-op).
        close(this, license);
        valid
    }

    #[test]
    fn a_product_id_is_twelve_upper_case_letters_or_digits() {
        assert!(is_store_id("9PN4LLBR8RCH"));
        assert!(is_store_id("9NL3WWNZLZZN"));
        assert!(!is_store_id(""));
        assert!(!is_store_id("9pn4llbr8rch"), "lower case is normalized before this check");
        assert!(!is_store_id("9PN4LLBR8RC"), "eleven");
        assert!(!is_store_id("9PN4LLBR8RCHX"), "thirteen");
        assert!(!is_store_id("9PN4-LLBR8R"), "a separator");
    }

    #[test]
    fn a_list_splits_on_commas_spaces_semicolons_and_newlines() {
        let ids = parse_store_ids("9PN4LLBR8RCH, 9NL3WWNZLZZN;9D2A85C8EDD3\n 9d7a431d7c90 ");
        assert_eq!(ids, ["9PN4LLBR8RCH", "9NL3WWNZLZZN", "9D2A85C8EDD3", "9D7A431D7C90"]);
    }

    /// The layer's own key is read from a settings file as every layer key
    /// is (its last line, whatever its section), so the settings the menu
    /// writes and a hand-edited file behave the same.
    #[test]
    fn owned_addons_is_read_from_a_settings_file_as_its_last_line() {
        let text = "[layer]\nowned_addons = default\nowned_addons = 9PN4LLBR8RCH, 9NL3WWNZLZZN\n";
        assert_eq!(
            crate::settings::layer_value_in(text, "owned_addons").as_deref(),
            Some("9PN4LLBR8RCH, 9NL3WWNZLZZN")
        );
    }

    #[test]
    fn a_list_keeps_each_id_once_and_drops_what_is_no_id() {
        let ids = parse_store_ids("9PN4LLBR8RCH,9PN4LLBR8RCH, junk, 9NL3WWNZLZZN");
        assert_eq!(ids, ["9PN4LLBR8RCH", "9NL3WWNZLZZN"]);
    }

    /// The default, the standard edition's case: no add-ons declared, so
    /// every id asked about gets an invalid licence. Nothing changes for a
    /// title that asks as it always did.
    #[test]
    fn without_a_declaration_no_add_on_is_owned() {
        declaring(&[], || {
            assert!(!ask("9PN4LLBR8RCH"));
            assert!(!ask("9NL3WWNZLZZN"));
            assert!(!ask("9D2A85C8EDD3"));
        });
    }

    /// A declared edition and pack are owned; a different, unknown or
    /// malformed id is not, even beside them.
    #[test]
    fn only_a_declared_product_is_owned_and_every_other_is_refused() {
        declaring(&["9PN4LLBR8RCH", "9NL3WWNZLZZN"], || {
            assert!(ask("9PN4LLBR8RCH"), "the Ultimate Edition upgrade");
            assert!(ask("9NL3WWNZLZZN"), "a pack");
            // Asked in another case, as a store id may arrive.
            assert!(ask("9pn4llbr8rch"));
            // A real-looking product id nobody declared.
            assert!(!ask("9D2A85C8EDD3"));
            // An empty, a short and a junk id: no product, no licence.
            assert!(!ask(""));
            assert!(!ask("9PN4LLBR8"));
            assert!(!ask("not a product id"));
        });
    }

    /// The same id asked twice gets the same answer, and two threads asking
    /// at once do not corrupt the list or each other's blocks.
    #[test]
    fn repeated_and_concurrent_asks_answer_the_same_way() {
        declaring(&["9PN4LLBR8RCH"], || {
            for _ in 0..3 {
                assert!(ask("9PN4LLBR8RCH"));
                assert!(!ask("9NL3WWNZLZZN"));
            }
            let barrier = std::sync::Arc::new(Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let barrier = barrier.clone();
                    std::thread::spawn(move || {
                        barrier.wait();
                        let owned = ask("9PN4LLBR8RCH");
                        let other = ask("9NL3WWNZLZZN");
                        (i, owned, other)
                    })
                })
                .collect();
            for t in threads {
                let (_i, owned, other) = t.join().unwrap();
                assert!(owned);
                assert!(!other);
            }
        });
    }

    /// The way the files name the ids: `default`, `none` and `off` (as on
    /// every layer key) declare none, and a list of ids is split as the
    /// store writes it.
    #[test]
    fn a_settings_value_names_no_ids_at_default_or_none() {
        for none in ["", "  ", "default", "DEFAULT", "none", "off"] {
            assert!(value_ids(none).is_empty(), "{none:?}");
        }
        assert_eq!(
            value_ids(" 9PN4LLBR8RCH, 9NL3WWNZLZZN "),
            ["9PN4LLBR8RCH", "9NL3WWNZLZZN"]
        );
    }

    /// The game's own licence is unchanged: the store still answers it as a
    /// full, active one, and the package's licence is still valid.
    #[test]
    fn the_game_licence_and_package_licence_are_unchanged() {
        let this = std::ptr::null();
        let mut b = block();
        assert_eq!(game_license_async(this, std::ptr::null(), &mut *b), S_OK);
        assert_eq!(xasync::XAsyncGetStatus(&mut *b, true), S_OK);
        let mut out = GameLicense {
            sku_store_id: [0; 18],
            is_active: false,
            is_trial_owned_by_this_user: false,
            is_disc_license: false,
            is_trial: false,
            _pad0: [0; 2],
            trial_seconds_remaining: 0,
            trial_unique_id: [0; 64],
            _pad1: [0; 4],
            expiration: 0,
        };
        assert_eq!(game_license_result(this, &mut *b, &mut out), S_OK);
        assert!(out.is_active && !out.is_trial);
    }
}
