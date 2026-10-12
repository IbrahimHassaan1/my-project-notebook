use std::collections::HashMap;

use crate::rect::Rect;

/// A tile-bucketed spatial index for culling and hit testing.
///
/// Objects are bucketed into fixed-size world-space tiles keyed by `i64`
/// grid coordinates. Unlike a quadtree rooted at the origin, tiling remains
/// exact and O(1) to address at any distance from the origin, which matters
/// on an infinite canvas (see architecture notes on floating origin).
///
/// Items whose bounds overlap several tiles are stored in each of those
/// tiles, so a query may return duplicates when tiles are re-visited by the
/// same item; callers that need uniqueness should deduplicate (object IDs
/// are cheap to dedupe). [`TileIndex::query_visit`] does not deduplicate.
#[derive(Debug)]
pub struct TileIndex<T> {
    tile_size: f64,
    tiles: HashMap<(i64, i64), Vec<(Rect, T)>>,
    len: usize,
}

impl<T> TileIndex<T> {
    /// Creates an index with the given tile size in world units.
    /// `tile_size` must be finite and positive; otherwise 1024 is used.
    #[must_use]
    pub fn new(tile_size: f64) -> Self {
        let tile_size = if tile_size.is_finite() && tile_size > 0.0 {
            tile_size
        } else {
            1024.0
        };
        Self {
            tile_size,
            tiles: HashMap::new(),
            len: 0,
        }
    }

    /// The configured tile size.
    #[must_use]
    pub fn tile_size(&self) -> f64 {
        self.tile_size
    }

    /// Number of indexed items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the index holds no items.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of occupied tiles.
    #[must_use]
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    fn tile_coord(&self, v: f64) -> i64 {
        // floor division, valid for negative and very large coordinates
        let idx = (v / self.tile_size).floor();
        if idx >= i64::MAX as f64 {
            i64::MAX
        } else if idx <= i64::MIN as f64 {
            i64::MIN
        } else {
            idx as i64
        }
    }

    /// Inserts an item with its world-space bounds.
    /// Bounds that are empty or non-finite are ignored. Items spanning
    /// several tiles are cloned into each tile.
    pub fn insert(&mut self, bounds: Rect, value: T)
    where
        T: Clone,
    {
        if !bounds.is_finite() {
            return;
        }
        let (x0, y0, x1, y1) = (
            self.tile_coord(bounds.left()),
            self.tile_coord(bounds.top()),
            self.tile_coord(bounds.right()),
            self.tile_coord(bounds.bottom()),
        );
        // Guard against absurd spans (e.g. bounds covering the whole world).
        let cols = (x1 - x0).unsigned_abs().saturating_add(1);
        let rows = (y1 - y0).unsigned_abs().saturating_add(1);
        let tile_count = cols.saturating_mul(rows);
        if tile_count > 1_000_000 {
            // Store in a single "oversized" tile at the top-left to avoid
            // pathological memory use; culling still sees the item for
            // queries that touch that anchor tile.
            self.tiles
                .entry((x0, y0))
                .or_default()
                .push((bounds, value));
            self.len += 1;
            return;
        }
        let mut tiles: Vec<(i64, i64)> =
            Vec::with_capacity(usize::try_from(tile_count).unwrap_or(0));
        for ty in y0.min(y1)..=y0.max(y1) {
            for tx in x0.min(x1)..=x0.max(x1) {
                tiles.push((tx, ty));
            }
        }
        let last = tiles.len().saturating_sub(1);
        let mut pending = Some(value);
        for (i, key) in tiles.into_iter().enumerate() {
            let v = if i == last {
                pending.take().expect("value present for final tile")
            } else {
                pending.as_ref().expect("value present").clone()
            };
            self.tiles.entry(key).or_default().push((bounds, v));
        }
        self.len += 1;
    }

    /// Visits every item whose tile is touched by `area`. May report the same
    /// item more than once; `f` receives `(bounds, &value)`.
    pub fn query_visit<'a>(&'a self, area: Rect, mut f: impl FnMut(Rect, &'a T)) {
        if !area.is_finite() || self.tiles.is_empty() {
            return;
        }
        let (x0, y0, x1, y1) = (
            self.tile_coord(area.left()),
            self.tile_coord(area.top()),
            self.tile_coord(area.right()),
            self.tile_coord(area.bottom()),
        );
        for ty in y0.min(y1)..=y0.max(y1) {
            for tx in x0.min(x1)..=x0.max(x1) {
                if let Some(items) = self.tiles.get(&(tx, ty)) {
                    for (bounds, value) in items {
                        if bounds.intersects(&area) {
                            f(*bounds, value);
                        }
                    }
                }
            }
        }
    }

    /// Returns every item in tiles touched by `area` (may contain duplicates).
    #[must_use]
    pub fn query(&self, area: Rect) -> Vec<(Rect, &T)> {
        let mut out = Vec::new();
        self.query_visit(area, |bounds, value| out.push((bounds, value)));
        out
    }

    /// Whether any item overlaps `area`.
    #[must_use]
    pub fn any_overlaps(&self, area: Rect) -> bool {
        let mut found = false;
        self.query_visit(area, |_, _| found = true);
        found
    }

    /// Visits every stored `(bounds, value)` entry in unspecified order.
    /// Items spanning multiple tiles are visited once per tile.
    pub fn for_each_item(&self, mut f: impl FnMut(&Rect, &T)) {
        for items in self.tiles.values() {
            for (bounds, value) in items {
                f(bounds, value);
            }
        }
    }

    /// Clears the index, keeping the tile size.
    pub fn clear(&mut self) {
        self.tiles.clear();
        self.len = 0;
    }

    /// The union of all indexed bounds.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        let mut acc: Option<Rect> = None;
        for items in self.tiles.values() {
            for (bounds, _) in items {
                acc = Some(match acc {
                    Some(r) => r.union(bounds),
                    None => *bounds,
                });
            }
        }
        acc
    }
}

impl<T> Default for TileIndex<T> {
    fn default() -> Self {
        Self::new(1024.0)
    }
}
