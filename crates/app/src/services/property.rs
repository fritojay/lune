//! Setting a QObject's read-only properties from Rust.

/// Sets a property's field, notifying QML only when the value changes.
macro_rules! set {
    ($self:ident.$field:ident, $changed:ident, $value:expr) => {{
        let value = $value;
        if $self.$field != value {
            $self.$field = value;
            $self.$changed();
        }
    }};
}

pub(crate) use set;
