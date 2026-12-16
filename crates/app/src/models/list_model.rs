//! What the list models share: each is a flat list of rows in one column,
//! built on qtbridge's item model base.

use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase};

/// `QAbstractItemModel::index` for a list of `len` rows.
pub fn index<M: QAbstractItemModel>(
    model: &M,
    row: i32,
    column: i32,
    parent: &QModelIndex,
    len: usize,
) -> QModelIndex {
    let in_list = usize::try_from(row).is_ok_and(|row| row < len);
    if parent.is_valid() || column != 0 || !in_list {
        return QModelIndex::default();
    }
    model.create_index(row, column, 0)
}

/// `QAbstractItemModel::column_count`: one column, and no children.
pub fn column_count(parent: &QModelIndex) -> i32 {
    i32::from(!parent.is_valid())
}

/// Each of `rows` changed. qtbridge's `dataChanged` names no roles, so the
/// views read every role of those rows again.
pub fn rows_changed<M: QAbstractItemModel>(model: &mut M, rows: &[i32]) {
    for &row in rows {
        let index = model.index(row, 0, &QModelIndex::default());
        model.data_changed(&index, &index);
    }
}

/// Every one of the model's `rows` rows changed, as one change.
pub fn all_rows_changed<M: QAbstractItemModel>(model: &mut M, rows: usize) {
    let Some(last) = rows
        .checked_sub(1)
        .and_then(|last| i32::try_from(last).ok())
    else {
        return;
    };
    let first = model.index(0, 0, &QModelIndex::default());
    let last = model.index(last, 0, &QModelIndex::default());
    model.data_changed(&first, &last);
}

/// Qt::UserRole. A model's roles are numbered from it in the order of its
/// role table: `(name QML reads it by, its value for a row)` pairs.
const FIRST_ROLE: i32 = 0x0100;

pub type Role<R> = (&'static str, fn(&R) -> QVariant);

/// Generic over `F` rather than taking [`Role`], so a table can have a row
/// type that borrows from its model, such as `fn(&Album<'_>) -> QVariant`.
pub fn data<R, F: Fn(&R) -> QVariant>(roles: &[(&str, F)], row: Option<&R>, role: i32) -> QVariant {
    let value = role
        .checked_sub(FIRST_ROLE)
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| roles.get(i));
    match (row, value) {
        (Some(row), Some((_, value))) => value(row),
        _ => QVariant::default(),
    }
}

pub fn role_names<F>(roles: &[(&str, F)]) -> QHash<QHashPair_i32_QByteArray> {
    let mut names = QHash::<QHashPair_i32_QByteArray>::default();
    for (id, (name, _)) in (FIRST_ROLE..).zip(roles) {
        names.insert(id, QByteArray::from(*name));
    }
    names
}

/// `None` for a negative row or one past the last.
pub fn item<T>(items: &[T], row: i32) -> Option<&T> {
    usize::try_from(row).ok().and_then(|row| items.get(row))
}

pub fn row_count(len: usize, parent: &QModelIndex) -> i32 {
    if parent.is_valid() {
        return 0;
    }
    i32::try_from(len).unwrap_or(i32::MAX)
}

pub fn text(text: &str) -> QVariant {
    QVariant::from(&QString::from(text))
}

#[cfg(test)]
#[path = "../tests/models/list_model_test.rs"]
mod tests;
