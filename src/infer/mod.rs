//! Type inference state that does not depend on what is being checked: inference
//! variables, what they stand for, and unification.
//!
//! An inference variable is a type or a const value that is not known yet. Inside a
//! [`Type`](crate::type_::Type) it is written as `Type::Unknown`, as
//! `NumericType::UnknownInteger` or `NumericType::UnknownFloat` for the type of an unsuffixed
//! literal, or as `ConstParameterValue::Unknown` for a const value. What a variable turned
//! out to be is recorded in the [`InferTable`] and nowhere else: a type that mentions a
//! variable is never rewritten when the variable is resolved, it is
//! [resolved](InferTable::resolve) when someone needs to look at it.
//!
//! There are no lifetimes in a `Type`, so there is no subtyping, and unification is plain
//! equality. Everything directional -- a `&mut T` passed where a `&T` is expected, `!` used
//! where any type is expected -- is a coercion and is decided by the checker before it
//! unifies.
//!
//! `Type::Infer` and `ConstParameterValue::Infer` are not variables. They mean that the
//! source said `_` and nobody allocated a variable for it. To the table they are opaque,
//! equal only to themselves, so whoever builds the types has to allocate a variable for
//! every `_` instead.

// Nothing outside the unit tests uses this module until the single-pass checker is built
// on top of it.
#![allow(dead_code, unused_imports)]

mod origin;
mod resolve;
mod table;
mod unify;

pub use self::{
    origin::VarOrigin,
    resolve::Unresolved,
    table::{InferTable, Snapshot, VarId, VarKind},
    unify::UnifyError,
};

#[cfg(test)]
mod test_utils {
    use {
        crate::{
            PackageId, ScopePath,
            definitions::ParameterValue,
            infer::VarOrigin,
            scope_path::ScopePathComponent,
            type_::{StructType, Type},
        },
        proc_macro2::Span,
        syn::Ident,
    };

    pub fn origin() -> VarOrigin {
        VarOrigin::Expression {
            span: Span::call_site(),
        }
    }

    /// A struct type called `name`, declared at the root of a test package.
    pub fn struct_type(name: &str, params: Vec<Type>) -> Type {
        let path = ScopePath::new_package_root(PackageId::new("test".into(), "test".into())).join(
            ScopePathComponent::Type(Ident::new(name, Span::call_site())),
        );
        StructType::new(path, params.into_iter().map(ParameterValue::Type).collect()).into()
    }

    pub fn tuple(fields: Vec<Type>) -> Type {
        crate::type_::TupleType::new(fields).into()
    }
}
