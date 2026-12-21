use super::Val;
#[cfg(test)]
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

const SHAPE_START: usize = 7;
const WIDTH: usize = super::runs::CHAIN_COLS.len();
pub(crate) type ChainValues = [Val; WIDTH];
pub(crate) type Shape = [Val; WIDTH - SHAPE_START];

#[derive(Debug)]
struct Origin {
    link: Val,
    addresses: [usize; 4],
    paths: [usize; 2],
    shape: usize,
}

/// Logical chain rows with shared path and stride values. The ordinary
/// row API can expand this backing when a caller requests complete rows.
#[derive(Debug, Default)]
pub(crate) struct PackedChainRows {
    origins: Vec<Origin>,
    addresses: Vec<Arc<Val>>,
    paths: Vec<Arc<Val>>,
    shapes: Vec<Arc<Shape>>,
    logical: OnceLock<Vec<Vec<Val>>>,
}

#[derive(Clone, Copy)]
pub(crate) enum ChainRowRef<'a> {
    Values(&'a [Val]),
    Packed(&'a PackedChainRows, usize),
}

impl<'a> ChainRowRef<'a> {
    pub(crate) fn field(self, column: usize) -> &'a Val {
        match self {
            Self::Values(row) => &row[column],
            Self::Packed(rows, index) => {
                let origin = &rows.origins[index];
                match column {
                    0 => &rows.addresses[origin.addresses[0]],
                    1 => &origin.link,
                    2 => &rows.addresses[origin.addresses[1]],
                    3 => &rows.paths[origin.paths[0]],
                    4 => &rows.addresses[origin.addresses[2]],
                    5 => &rows.paths[origin.paths[1]],
                    6 => &rows.addresses[origin.addresses[3]],
                    _ => &rows.shapes[origin.shape][column - SHAPE_START],
                }
            }
        }
    }

    pub(crate) fn columns(self, range: Range<usize>) -> impl ExactSizeIterator<Item = &'a Val> {
        range.map(move |column| self.field(column))
    }

    pub(crate) fn fields(self) -> impl ExactSizeIterator<Item = &'a Val> {
        self.columns(0..WIDTH)
    }
}

impl fmt::Debug for ChainRowRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.fields()).finish()
    }
}

impl PackedChainRows {
    pub(crate) fn len(&self) -> usize {
        self.origins.len()
    }

    pub(crate) fn views(&self) -> impl ExactSizeIterator<Item = ChainRowRef<'_>> {
        (0..self.len()).map(|index| ChainRowRef::Packed(self, index))
    }

    pub(crate) fn rows(&self) -> &[Vec<Val>] {
        self.logical.get_or_init(|| self.expand())
    }

    pub(crate) fn into_rows(mut self) -> Vec<Vec<Val>> {
        self.logical.take().unwrap_or_else(|| self.expand())
    }

    pub(crate) fn rows_for_mutation(&self) -> Vec<Vec<Val>> {
        self.logical.get().cloned().unwrap_or_else(|| self.expand())
    }

    fn expand(&self) -> Vec<Vec<Val>> {
        self.views()
            .map(|view| view.fields().cloned().collect())
            .collect()
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct ChainRowBuilder {
    rows: PackedChainRows,
    address_ids: BTreeMap<Arc<Val>, usize>,
    path_ids: BTreeMap<Arc<Val>, usize>,
    shape_ids: BTreeMap<Arc<Shape>, usize>,
}

#[cfg(test)]
impl ChainRowBuilder {
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn intern_shape(&mut self, shape: Shape) -> usize {
        intern(shape, &mut self.shape_ids, &mut self.rows.shapes)
    }

    pub(crate) fn push(&mut self, row: ChainValues) {
        let [term, link, lane, a, a_pin, b, b_pin, shape @ ..] = row;
        let shape = self.intern_shape(shape);
        self.push_origin([term, link, lane, a, a_pin, b, b_pin], shape);
    }

    pub(crate) fn push_origin(&mut self, origin: [Val; SHAPE_START], shape: usize) {
        let [term, link, lane, a, a_pin, b, b_pin] = origin;
        let paths = [a, b].map(|path| intern(path, &mut self.path_ids, &mut self.rows.paths));
        let addresses = [term, lane, a_pin, b_pin]
            .map(|value| intern(value, &mut self.address_ids, &mut self.rows.addresses));
        self.rows.origins.push(Origin {
            link,
            addresses,
            paths,
            shape,
        });
    }

    pub(crate) fn views_from(
        &self,
        start: usize,
    ) -> impl ExactSizeIterator<Item = ChainRowRef<'_>> {
        (start..self.len()).map(|index| ChainRowRef::Packed(&self.rows, index))
    }

    pub(crate) fn change_shape(
        &mut self,
        index: usize,
        changes: impl IntoIterator<Item = (usize, Val)>,
    ) {
        let mut shape = self.rows.shapes[self.rows.origins[index].shape]
            .as_ref()
            .clone();
        for (column, value) in changes {
            shape[column - SHAPE_START] = value;
        }
        self.rows.origins[index].shape = intern(shape, &mut self.shape_ids, &mut self.rows.shapes);
    }

    pub(crate) fn remove_from(&mut self, start: usize, removed: &[bool]) {
        let mut kept = start;
        for (index, &removed) in removed.iter().enumerate() {
            if !removed {
                self.rows.origins.swap(kept, start + index);
                kept += 1;
            }
        }
        self.rows.origins.truncate(kept);
    }

    pub(crate) fn finish(self) -> PackedChainRows {
        self.rows
    }
}

#[cfg(test)]
fn intern<T: Ord>(value: T, ids: &mut BTreeMap<Arc<T>, usize>, values: &mut Vec<Arc<T>>) -> usize {
    if let Some(&id) = ids.get(&value) {
        return id;
    }
    let id = values.len();
    let value = Arc::new(value);
    ids.insert(Arc::clone(&value), id);
    values.push(value);
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_origin_addresses_keep_exact_borrowed_and_logical_rows() {
        let mut builder = ChainRowBuilder::default();
        let mut expected = Vec::new();
        for link in [-900, 700, i64::MAX] {
            let mut row = std::array::from_fn(|_| Val::Null);
            row[..7].clone_from_slice(&[
                Val::Int(9),
                Val::Int(link),
                Val::Int(0),
                Val::text("2/3"),
                Val::Int(-4),
                Val::text("2/17"),
                Val::Int(9),
            ]);
            expected.push(row.to_vec());
            builder.push(row);
        }
        let packed = builder.finish();
        assert_eq!(packed.addresses.len(), 3);
        assert!(std::mem::size_of::<Origin>() < std::mem::size_of::<[Val; 5]>());
        assert_eq!(
            packed
                .views()
                .map(|row| row.fields().cloned().collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(packed.rows(), expected);
    }
}
