use loco_rs::{controller::views::pagination::PagerMeta, model::query::PageResponse};
use ts_rs::TS;

/// A page of results: the items, plus the framework's pagination metadata
/// flattened alongside them.
///
/// The field names are exactly `PagerMeta`'s (`page`, `page_size`,
/// `total_pages`, `total_items`), so an app has one pagination vocabulary
/// whether a handler answers with this typed envelope or with the framework's
/// own `Pager`. Build it with [`Page::from_query`] or [`Page::new`] rather than
/// by hand: that is what keeps the two in step.
#[derive(serde::Serialize, serde::Deserialize, TS)]
pub struct Page<T: TS> {
    pub items: Vec<T>,
    #[ts(type = "number")]
    pub page: u64,
    #[ts(type = "number")]
    pub page_size: u64,
    #[ts(type = "number")]
    pub total_pages: u64,
    #[ts(type = "number")]
    pub total_items: u64,
}

impl<T: TS> Page<T> {
    /// Build a page from a paginated query (`query::paginate`,
    /// `query::fetch_page`), mapping each model onto its DTO.
    pub fn from_query<M>(res: PageResponse<M>) -> Self
    where
        T: From<M>,
    {
        let items = res.page.into_iter().map(T::from).collect();
        Self::new(&res.meta, items)
    }

    /// Build a page from items that took more than one query to put together.
    #[must_use]
    pub const fn new(meta: &PagerMeta, items: Vec<T>) -> Self {
        Self {
            items,
            page: meta.page,
            page_size: meta.page_size,
            total_pages: meta.total_pages,
            total_items: meta.total_items,
        }
    }
}
