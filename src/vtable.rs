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
            DynCompatibility, FunctionDefinition, ImplItemDefinition, Knowns, SubstitutionContext,
            TraitInstance, TraitPath, dyn_binding_mapping, dyn_traits, method_dyn_compatibility,
        },
        error::{Context, ErrorLevel, Result},
        execution::OwnedMemoryBuffer,
        instantiations::VtableKey,
        packages::{Definitions, TraitRequest},
        type_::{DynType, Type},
    },
    proc_macro2::Span,
    std::sync::Arc,
    syn::Ident,
};

pub const VTABLE_DROP_SLOT: usize = 0;
pub const VTABLE_SIZE_SLOT: usize = 1;
pub const VTABLE_ALIGN_SLOT: usize = 2;
/// Slots every trait object has before its first method.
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

/// The words an interpreted trait object's metadata pointer points at.
///
/// Held for the life of the interpreter, like an evaluated const, so that a trait object
/// handed to interpreted code stays usable for as long as that code can reach it.
#[derive(Debug)]
pub struct Vtable {
    buffer: OwnedMemoryBuffer,
    /// The type that was erased. Nothing in memory says what a trait object's data pointer
    /// points at, so following one needs this.
    concrete_type: Type,
}

impl Vtable {
    /// What a trait object carries beside its data pointer.
    pub fn addr(&self) -> usize {
        self.buffer.as_ref().addr()
    }

    /// The type the trait object erased.
    pub fn concrete_type(&self) -> &Type {
        &self.concrete_type
    }
}

/// The size the vtable at `addr` records for the type it erased.
///
/// Read from the vtable rather than from the registry, because this is what `size_of_val`
/// needs and a pointer that cannot be followed still has a size.
pub fn vtable_pointee_size(addr: usize, context: Definitions<'_>) -> Result<usize> {
    let word = size_of::<usize>();
    context
        .memory
        .load_ref(addr + VTABLE_SIZE_SLOT * word, word)?
        .load_value()
}

/// The vtable for `type_` seen as `dyn_`, allocated and filled on first request.
pub fn vtable(
    type_: &Type,
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    span: &Span,
    error_level: ErrorLevel,
) -> Result<Arc<Vtable>> {
    let key = VtableKey {
        type_: type_.clone(),
        dyn_: dyn_.clone(),
    };
    context
        .instantiations
        .vtables
        .get_or_compute(&key, error_level, || {
            build_vtable(type_, dyn_, context, knowns, span, error_level).map(Arc::new)
        })
        .inspect(|vtable| {
            // By address, so that following a trait object pointer can get back here. The
            // registry also keeps the buffer alive past an `Instantiations` invalidation,
            // which an address already handed to interpreted code depends on.
            context.memory.register_vtable(vtable);
        })
}

/// Fill in the header, then one function pointer per slot the layout assigns.
fn build_vtable(
    type_: &Type,
    dyn_: &DynType,
    context: Definitions<'_>,
    knowns: &Knowns,
    span: &Span,
    error_level: ErrorLevel,
) -> Result<Vtable> {
    let layout = vtable_layout(dyn_, context, knowns, error_level)?;
    let memory_layout = type_.memory_layout(context)?;
    let word = size_of::<usize>();
    let buffer = context
        .memory
        .allocate_buffer(layout.slot_count() * word, align_of::<usize>())?;
    let words = buffer.as_ref();
    let slot = |index: usize| words.slice(index * word..(index + 1) * word);

    // `drop_in_place` for the erased type, the same definition an ordinary drop calls.
    let drop_fn = context
        .instantiations
        .drop_code
        .get_or_compute(type_, error_level, || {
            Ok(FunctionDefinition::new_drop_code(type_.clone(), span))
        })?;
    slot(VTABLE_DROP_SLOT)?.store_fn(&drop_fn, context.memory)?;
    slot(VTABLE_SIZE_SLOT)?.store_value(
        &memory_layout
            .size
            .context(error_level, "a trait object cannot erase an unsized type")?,
    )?;
    slot(VTABLE_ALIGN_SLOT)?.store_value(&memory_layout.alignment)?;

    for (index, method) in layout.methods().iter().enumerate() {
        let impl_ = context.trait_impl(
            type_,
            TraitRequest::Instance(&method.trait_),
            knowns,
            error_level,
        )?;
        let function = impl_.method(&method.ident)?.as_function();
        slot(VTABLE_HEADER_SLOTS + index)?.store_fn(function, context.memory)?;
    }

    Ok(Vtable {
        buffer,
        concrete_type: type_.clone(),
    })
}

/// Which slot each dyn-dispatchable method of one trait object occupies.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VtableLayout {
    /// One entry per slot after the header, in slot order.
    methods: Vec<VtableMethod>,
}

impl VtableLayout {
    /// The methods the vtable holds, in slot order. The first is at [`VTABLE_HEADER_SLOTS`].
    pub fn methods(&self) -> &[VtableMethod] {
        &self.methods
    }

    /// How many words a vtable for this layout occupies.
    pub fn slot_count(&self) -> usize {
        VTABLE_HEADER_SLOTS + self.methods.len()
    }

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
