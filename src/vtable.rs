//! Vtable layouts: which slot each method of a trait object occupies.
//!
//! A slot number is the whole of the agreement between the two sides of dynamic dispatch.
//! The unsizing that builds a trait object fills the slots, and a call on a trait object
//! reads one; both consult the layout for the same [`DynType`], so neither has to know
//! anything about the other.
//!
//! The first three slots hold what every trait object needs regardless of its trait, in the
//! order `rustc` uses. Only the drop slot is filled today; the other two are what
//! `size_of_val` and `align_of_val` will read.

use {
    crate::{
        Error, ErrorId,
        definitions::{
            DynCompatibility, ImplItemDefinition, Knowns, SubstitutionContext, TraitInstance,
            TraitPath, dyn_binding_mapping, dyn_traits, method_dyn_compatibility,
        },
        error::{ErrorLevel, Result},
        packages::Definitions,
        type_::DynType,
    },
    std::sync::Arc,
    syn::Ident,
};

/// Slots every trait object has before its first method: `drop_in_place`, `size`, `alignment`.
pub const VTABLE_HEADER_SLOTS: usize = 3;

/// One method of a trait object, as a vtable slot names it.
///
/// The declaring trait is carried with its arguments rather than as a bare path, because
/// filling the slot means finding that trait's implementation for the erased type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VtableMethod {
    trait_: TraitInstance,
    ident: Ident,
}

/// Which slot each dyn-dispatchable method of one trait object occupies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VtableLayout {
    /// One entry per slot after the header, in slot order.
    methods: Vec<VtableMethod>,
}

impl VtableLayout {
    /// The slot holding `trait_path::ident`, or `None` when the trait object cannot dispatch it
    /// (that happens when the method has `where Self: Sized` bound).
    pub fn slot(&self, trait_path: &TraitPath, ident: &Ident) -> Option<usize> {
        let index = self.methods.iter().position(|method| {
            method.trait_.trait_().trait_path() == trait_path && method.ident == *ident
        })?;
        Some(VTABLE_HEADER_SLOTS + index)
    }
}

/// The layout for a trait object type, computed once.
pub fn vtable_layout(
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<Arc<VtableLayout>> {
    context
        .instantiations
        .vtable_layouts
        .get_or_compute(dyn_, error_level, || {
            compute_vtable_layout(dyn_, context, knowns, error_level).map(Arc::new)
        })
}

/// Slots are assigned by walking the principal trait and then its supertraits, each trait's
/// methods in declaration order. Only stability matters -- both sides read this same layout.
fn compute_vtable_layout(
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    error_level: ErrorLevel,
) -> Result<VtableLayout> {
    let traits = dyn_traits(dyn_.trait_(), context, knowns, error_level)?;
    let bindings_mapping = dyn_binding_mapping(dyn_, &traits)?;
    let bindings = SubstitutionContext::new(context, &bindings_mapping, knowns, error_level);
    let mut methods = Vec::new();
    for trait_ in traits.iter() {
        let definition = trait_.definition(context, knowns, error_level)?;
        for item in definition.items() {
            let ImplItemDefinition::Method(method) = item else {
                continue;
            };
            match method_dyn_compatibility(trait_, method, bindings)? {
                DynCompatibility::Dispatchable => methods.push(VtableMethod {
                    trait_: trait_.clone(),
                    ident: method.ident().clone(),
                }),
                // `where Self: Sized` leaves the method out of the vtable, and out of what a
                // trait object receiver can call.
                DynCompatibility::ExcludedBySized => {}
                // The type could not have been built: `resolve_trait_object` refuses a trait
                // with an undispatchable method.
                DynCompatibility::Incompatible(reason) => {
                    return Err(Error::new_spanless(
                        ErrorId::Internal,
                        format!(
                            "`{dyn_}` exists but its method `{}` cannot be dispatched: {reason}",
                            method.ident(),
                        ),
                        ErrorLevel::Detailed,
                    ));
                }
            }
        }
    }
    Ok(VtableLayout { methods })
}
