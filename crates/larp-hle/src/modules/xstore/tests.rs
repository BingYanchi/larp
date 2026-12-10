use super::*;
use std::ptr::{null, null_mut};

fn block() -> AsyncBlock {
    AsyncBlock {
        queue: null(),
        context: null_mut(),
        callback: None,
        internal: [0; 4],
    }
}

fn result(block: &mut AsyncBlock) -> Handle {
    let mut out = null();
    assert_eq!(query_result(null(), block, &mut out), S_OK);
    assert!(!out.is_null());
    out
}

#[derive(Default)]
struct Seen {
    ids: Vec<String>,
    stop: bool,
    close: Option<Handle>,
}

extern "system" fn collect(product: *const catalog::Product, context: *mut c_void) -> bool {
    // SAFETY: the enumerator passes a live product and tests supply Seen.
    let (product, seen) = unsafe { (&*product, &mut *context.cast::<Seen>()) };
    let id = text(product.store_id).unwrap();
    assert_eq!(id.len(), 12); // store id + '/' + four-digit SKU + NUL fits 18 bytes
    seen.ids.push(id);
    assert!(!text(product.title).unwrap().is_empty());
    assert!(!text(product.description).unwrap().is_empty());
    assert!(!product.is_in_user_collection);
    assert_eq!(product.skus_count, 1);
    // SAFETY: fixtures contain one static SKU.
    let sku = unsafe { &*product.skus };
    assert_eq!(text(sku.sku_id).as_deref(), Some("0010"));
    assert!(!sku.is_in_user_collection);
    assert_eq!(sku.collection_data.quantity, 0);
    assert_eq!(sku.price.price, product.price.price);
    if let Some(handle) = seen.close.take() {
        // Re-entry must not deadlock; static data stays live after closing.
        assert!(query(handle).is_some());
        close_query(null(), handle);
        assert!(!text(product.title).unwrap().is_empty());
    }
    !seen.stop
}

fn enumerate(handle: Handle, seen: &mut Seen) {
    assert_eq!(
        enumerate_products(null(), handle, (seen as *mut Seen).cast(), Some(collect)),
        S_OK
    );
}

#[test]
fn product_abi_matches_x64_field_offsets() {
    use std::mem::offset_of;
    assert_eq!(size_of::<catalog::Price>(), 88);
    assert_eq!(offset_of!(catalog::Price, currency_code), 16);
    assert_eq!(offset_of!(catalog::Price, formatted_price), 40);
    assert_eq!(offset_of!(catalog::Price, sale_end_date), 80);
    assert_eq!(size_of::<catalog::Product>(), 208);
    assert_eq!(offset_of!(catalog::Product, price), 56);
    assert_eq!(offset_of!(catalog::Product, is_in_user_collection), 145);
    assert_eq!(offset_of!(catalog::Product, skus), 168);
    assert_eq!(size_of::<catalog::Sku>(), 272);
    assert_eq!(offset_of!(catalog::Sku, collection_data), 128);
}

#[test]
fn preview_pages_filter_snapshot_and_close_independently() {
    let mut block = block();
    assert_eq!(associated_query(true, 0x03, 1, &mut block), S_OK);
    // Null output must not consume the result.
    assert_eq!(query_result(null(), &mut block, null_mut()), E_INVALIDARG);
    let first = result(&mut block);
    let mut seen = Seen::default();
    enumerate(first, &mut seen);
    assert_eq!(seen.ids, ["LARPMOCK0001"]);
    assert!(has_more_pages(null(), first));
    assert_eq!(next_page_async(null(), first, &mut block), S_OK);
    let second = result(&mut block);
    assert_ne!(first, second);
    close_query(null(), first);
    assert!(query(first).is_none());
    assert_eq!(
        enumerate_products(null(), first, null_mut(), Some(collect)),
        E_INVALIDARG
    );
    seen.ids.clear();
    enumerate(second, &mut seen);
    assert_eq!(seen.ids, ["LARPMOCK0002"]);
    assert!(!has_more_pages(null(), second));
    assert_eq!(next_page_async(null(), second, &mut block), S_OK);
    let mut out = null();
    assert_eq!(
        query_result(null(), &mut block, &mut out),
        E_ILLEGAL_METHOD_CALL
    );
    close_query(null(), second);

    assert_eq!(associated_query(true, 0x01, u32::MAX, &mut block), S_OK);
    let filtered = result(&mut block);
    seen.ids.clear();
    enumerate(filtered, &mut seen);
    assert_eq!(seen.ids, ["LARPMOCK0002"]);
    assert!(!has_more_pages(null(), filtered));
    close_query(null(), filtered);
}

#[test]
fn preview_callback_can_stop_and_reenter() {
    let mut block = block();
    assert_eq!(associated_query(true, 0x03, 2, &mut block), S_OK);
    let handle = result(&mut block);
    assert_eq!(
        enumerate_products(null(), handle, null_mut(), None),
        E_INVALIDARG
    );
    let mut seen = Seen {
        stop: true,
        close: Some(handle),
        ..Seen::default()
    };
    enumerate(handle, &mut seen);
    assert_eq!(seen.ids.len(), 1);
    assert!(query(handle).is_none());
}

#[test]
fn preview_completion_runs_on_the_requested_completion_port() {
    extern "system" fn completed(block: *mut AsyncBlock) {
        // SAFETY: this test retains the block and Seen until after dispatch.
        let block = unsafe { &mut *block };
        let handle = result(block);
        let seen = unsafe { &mut *block.context.cast::<Seen>() };
        enumerate(handle, seen);
        close_query(null(), handle);
    }
    let mut queue = null();
    assert_eq!(xasync::XTaskQueueCreate(3, 0, &mut queue), S_OK); // immediate work, manual completion
    let mut seen = Seen::default();
    let mut block = block();
    block.queue = queue;
    block.context = (&mut seen as *mut Seen).cast();
    block.callback = Some(completed);
    assert_eq!(associated_query(true, 0x03, 2, &mut block), S_OK);
    assert!(seen.ids.is_empty());
    assert!(xasync::XTaskQueueDispatch(queue, 1, 0));
    assert_eq!(seen.ids.len(), 2);
    xasync::XTaskQueueCloseHandle(queue);
}

#[test]
fn empty_entitlements_and_unknown_kinds_grant_nothing() {
    let mut block = block();
    assert_eq!(
        entitled_products_async(null(), null(), u32::MAX, 1, &mut block),
        S_OK
    );
    let entitled = result(&mut block);
    let mut seen = Seen::default();
    enumerate(entitled, &mut seen);
    assert!(seen.ids.is_empty());
    assert!(!has_more_pages(null(), entitled));
    close_query(null(), entitled);
    assert_eq!(associated_query(true, 0x04, 1, &mut block), S_OK);
    let empty = result(&mut block);
    enumerate(empty, &mut seen);
    assert!(seen.ids.is_empty());
    close_query(null(), empty);

    assert_eq!(
        license_for_durables_async(null(), null(), c"LARPMOCK0001".as_ptr(), &mut block),
        S_OK
    );
    let mut license = null();
    assert_eq!(license_result(null(), &mut block, &mut license), S_OK);
    assert!(!is_license_valid(null(), license));
    assert!(game_license().is_active);
}

#[test]
fn default_store_error_and_bad_queries_remain_errors() {
    let mut block = block();
    assert_eq!(associated_query(false, 0x03, 1, &mut block), S_OK);
    let mut out = null();
    assert_eq!(query_result(null(), &mut block, &mut out), NETWORK_ERROR);
    assert!(out.is_null());
    assert_eq!(associated_query(true, 0x03, 0, &mut block), E_INVALIDARG);
    assert_eq!(next_page_async(null(), null(), &mut block), E_INVALIDARG);
    assert_eq!(
        enumerate_products(null(), null(), null_mut(), Some(collect)),
        E_INVALIDARG
    );
}

// Run this test both with LARP_XSTORE_MOCK unset and set to 1. It exercises
// the actual vtable entry points without mutating the environment in-process.
#[test]
fn process_switch_gates_catalog_but_never_enables_purchases() {
    let mut block = block();
    assert_eq!(
        associated_products_async(null(), null(), 0x03, 2, &mut block),
        S_OK
    );
    let mut out = null();
    let hr = query_result(null(), &mut block, &mut out);
    if *MOCK {
        assert_eq!(hr, S_OK);
        let mut seen = Seen::default();
        enumerate(out, &mut seen);
        assert_eq!(seen.ids.len(), 2);
        close_query(null(), out);
        let ids = [c"LARPMOCK0002".as_ptr(), c"UNKNOWN".as_ptr()];
        assert_eq!(
            products_async(null(), null(), 0x03, ids.as_ptr(), 2, null(), 0, &mut block),
            S_OK
        );
        let detail = result(&mut block);
        seen.ids.clear();
        enumerate(detail, &mut seen);
        assert_eq!(seen.ids, ["LARPMOCK0002"]);
        close_query(null(), detail);
        assert_eq!(
            products_async(null(), null(), 0x03, null(), 1, null(), 0, &mut block),
            E_INVALIDARG
        );
        assert_eq!(
            products_async(
                null(),
                null(),
                0x03,
                ids.as_ptr(),
                101,
                null(),
                0,
                &mut block
            ),
            E_INVALIDARG
        );
        assert_eq!(
            products_async(null(), null(), 0x03, ids.as_ptr(), 0, null(), 0, &mut block),
            E_INVALIDARG
        );
    } else {
        assert_eq!(hr, NETWORK_ERROR);
    }
    assert_eq!(
        purchase_ui_async(
            null(),
            null(),
            c"LARPMOCK0001".as_ptr(),
            null(),
            null(),
            &mut block
        ),
        S_OK
    );
    assert_eq!(status(null(), &mut block), NETWORK_ERROR);
    assert_eq!(
        product_page_ui_async(null(), null(), c"LARPMOCK0001".as_ptr(), &mut block),
        S_OK
    );
    assert_eq!(status(null(), &mut block), NETWORK_ERROR);
    assert_eq!(install_async(null(), null(), null(), 0, &mut block), S_OK);
    assert_eq!(status(null(), &mut block), NETWORK_ERROR);
}
