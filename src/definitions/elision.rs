//! Lifetime elision: adding explicit lifetimes to a function signature that omits them.
//!
//! Every unspecified lifetime in an argument is separate. Unspecified lifetime in the
//! return type becomes the lifetime of `&self` or `&mut self` if the function has such a receiver,
//! and otherwise the one lifetime the arguments mention, if they mention exactly one.
//!
//! A lifetime inside a function pointer or a trait object belongs to that type, not to the
//! signature, and is left as it is.
//!
//! Where there is nothing to take a lifetime from -- the type of a field, or a return type
//! the arguments do not decide -- leaving it out is an error. For a return type that is
//! [`check_elided_return_type`]'s to say, which counts lifetimes as they are written.

use {
    crate::{
        error::Result,
        infer::TypeMap,
        path_resolver::ResolutionContext,
        type_::{Region, Type, missing_lifetime_specifier, resolve_lifetime},
    },
    proc_macro2::Ident,
};

/// A signature with the elision rules applied.
pub struct Elided {
    pub arguments: Vec<Type>,
    pub return_type: Type,
}

/// Apply the elision rules to the argument types and the return type of a signature.
///
/// What cannot be decided stays erased, which asks nothing of a caller.
pub fn elide_lifetimes(arguments: Vec<Type>, return_type: Type, has_receiver: bool) -> Elided {
    let mut name = Replace::new(Region::Anon);
    let arguments: Vec<Type> = arguments
        .iter()
        .map(|argument| name.map_type(argument))
        .collect();

    let receiver = match arguments.first() {
        Some(Type::Ref(receiver)) if has_receiver => Some(receiver.region().clone()),
        _ => None,
    };
    let output = receiver.or_else(|| {
        let mut mentioned = Vec::new();
        for argument in &arguments {
            Replace::new(|_| Region::Erased)
                .visiting(|region| {
                    if !mentioned.contains(region) {
                        mentioned.push(region.clone());
                    }
                })
                .map_type(argument);
        }
        match mentioned.as_slice() {
            [region] => Some(region.clone()),
            _ => None,
        }
    });
    let return_type = match &output {
        Some(region) => Replace::new(|_| region.clone()).map_type(&return_type),
        None => return_type,
    };
    Elided {
        arguments,
        return_type,
    }
}

/// Check that an ommitted lifetime the return type of `signature` can be elided.
/// It can be elided to the lifetime of a receiver that is a reference to `Self`,
/// or else the lifetime of the arguments, if there is exactly one.
///
/// Lifetimes are counted as the signature writes them, each one left out being one of its
/// own: the `&` of a reference, a `'_`, and every lifetime parameter of a type or trait
/// that is named without lifetime arguments. That is why this reads the syntax and not the
/// types it stands for: `Self` and a type alias count for what they are written with, not
/// for what is behind them.
pub fn check_elided_return_type(
    context: ResolutionContext<'_>,
    signature: &syn::Signature,
) -> Result<()> {
    let syn::ReturnType::Type(_, return_type) = &signature.output else {
        return Ok(());
    };
    let mut returned = Mentioned::new(context, false);
    returned.type_(return_type)?;
    if returned.elided == 0 {
        return Ok(());
    }
    let mut arguments = Mentioned::new(context, true);
    for argument in &signature.inputs {
        match argument {
            syn::FnArg::Typed(argument) => arguments.type_(&argument.ty)?,
            syn::FnArg::Receiver(receiver) => match &receiver.kind {
                syn::ReceiverKind::Reference(..) => return Ok(()),
                syn::ReceiverKind::Typed(_colon, type_) => {
                    if has_reference_to_self(type_) {
                        return Ok(());
                    }
                    arguments.type_(type_)?;
                }
                _ => {}
            },
        }
    }
    if arguments.named.len() + arguments.elided == 1 {
        Ok(())
    } else {
        Err(missing_lifetime_specifier(return_type, context.error_level))
    }
}

/// Whether `type_`, the type a receiver is declared with, has a `&Self` or `&mut Self` in
/// it, as `self: Pin<&mut Self>` does.
fn has_reference_to_self(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::Reference(reference) => {
            is_self(&reference.elem) || has_reference_to_self(&reference.elem)
        }
        syn::Type::Paren(syn::TypeParen { elem, .. })
        | syn::Type::Group(syn::TypeGroup { elem, .. }) => has_reference_to_self(elem),
        syn::Type::Path(path) => path.path.segments.iter().any(|segment| {
            let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                return false;
            };
            arguments.args.iter().any(|argument| match argument {
                syn::GenericArgument::Type(type_) => has_reference_to_self(type_),
                _ => false,
            })
        }),
        _ => false,
    }
}

/// Whether `type_` is written `Self`.
fn is_self(type_: &syn::Type) -> bool {
    match type_ {
        syn::Type::Paren(syn::TypeParen { elem, .. })
        | syn::Type::Group(syn::TypeGroup { elem, .. }) => is_self(elem),
        syn::Type::Path(path) => path.qself.is_none() && path.path.is_ident("Self"),
        _ => false,
    }
}

/// The lifetimes that types of a signature mention, as they are written.
///
/// A function pointer and the parenthesized arguments of an `Fn` trait declare the
/// lifetimes they leave out themselves, so nothing inside them is counted.
struct Mentioned<'a> {
    context: ResolutionContext<'a>,
    /// The lifetimes written by name, each once.
    named: Vec<Region>,
    /// How many are left out.
    elided: usize,
    /// The names that a `for<'a>` around the current position declares.
    bound: Vec<Ident>,
    /// Whether these are the types of arguments. An `impl Trait` there is a type parameter
    /// of the function, and the lifetimes in its bounds are not ones of the argument.
    is_of_arguments: bool,
}

impl<'a> Mentioned<'a> {
    fn new(context: ResolutionContext<'a>, is_of_arguments: bool) -> Self {
        Self {
            context,
            named: Vec::new(),
            elided: 0,
            bound: Vec::new(),
            is_of_arguments,
        }
    }

    fn type_(&mut self, type_: &syn::Type) -> Result<()> {
        match type_ {
            syn::Type::Reference(reference) => {
                match &reference.lifetime {
                    Some(lifetime) => self.lifetime(lifetime)?,
                    None => self.elided += 1,
                }
                self.type_(&reference.elem)
            }
            syn::Type::Path(path) => {
                if let Some(qself) = &path.qself {
                    self.type_(&qself.ty)?;
                }
                self.path(path.qself.as_ref(), &path.path)
            }
            syn::Type::TraitObject(object) => self.bounds(&object.bounds),
            syn::Type::ImplTrait(impl_trait) => {
                if self.is_of_arguments {
                    Ok(())
                } else {
                    self.bounds(&impl_trait.bounds)
                }
            }
            syn::Type::Tuple(tuple) => {
                for item in &tuple.elems {
                    self.type_(item)?;
                }
                Ok(())
            }
            syn::Type::Array(syn::TypeArray { elem, .. })
            | syn::Type::Slice(syn::TypeSlice { elem, .. })
            | syn::Type::Ptr(syn::TypePtr { elem, .. })
            | syn::Type::Paren(syn::TypeParen { elem, .. })
            | syn::Type::Group(syn::TypeGroup { elem, .. }) => self.type_(elem),
            _ => Ok(()),
        }
    }

    fn path(&mut self, qself: Option<&syn::QSelf>, path: &syn::Path) -> Result<()> {
        // Where the path names the item it is about: at its end, and for a qualified path
        // also at the end of its trait.
        let item_index = path.segments.len().saturating_sub(1);
        let trait_index = qself.and_then(|qself| qself.position.checked_sub(1));
        for (index, segment) in path.segments.iter().enumerate() {
            let arguments = match &segment.arguments {
                syn::PathArguments::None => {
                    if index != item_index && Some(index) != trait_index {
                        continue;
                    }
                    None
                }
                syn::PathArguments::AngleBracketed(arguments) => Some(arguments),
                // Lifetimes left out in there are declared there.
                syn::PathArguments::Parenthesized(_) => continue,
            };
            let generics = self.context.segment_generics(qself, path, index)?;
            let mut are_lifetimes_written = false;
            // The position among the type and const arguments.
            let mut position = 0;
            for argument in arguments.iter().flat_map(|arguments| &arguments.args) {
                match argument {
                    syn::GenericArgument::Lifetime(lifetime) => {
                        are_lifetimes_written = true;
                        self.lifetime(lifetime)?;
                    }
                    syn::GenericArgument::Type(type_) => {
                        // A const argument such as `N` is written like a type. The
                        // parameter it is for says which it is.
                        let is_const = generics.as_ref().is_some_and(|generics| {
                            generics
                                .params
                                .get(position)
                                .is_some_and(|parameter| parameter.as_const().is_some())
                        });
                        if !is_const {
                            self.type_(type_)?;
                        }
                        position += 1;
                    }
                    syn::GenericArgument::Const(_) => position += 1,
                    syn::GenericArgument::AssocType(binding) => self.type_(&binding.ty)?,
                    syn::GenericArgument::Constraint(constraint) => {
                        self.bounds(&constraint.bounds)?;
                    }
                    _ => {}
                }
            }
            // The lifetime parameters of the item, when the path gives none of them.
            if !are_lifetimes_written && let Some(generics) = generics {
                self.elided += generics.lifetime_count;
            }
        }
        Ok(())
    }

    fn bounds<'b>(
        &mut self,
        bounds: impl IntoIterator<Item = &'b syn::TypeParamBound>,
    ) -> Result<()> {
        for bound in bounds {
            match bound {
                syn::TypeParamBound::Trait(bound) => {
                    let outer = self.bound.len();
                    if let Some(lifetimes) = &bound.lifetimes {
                        for parameter in &lifetimes.lifetimes {
                            if let syn::GenericParam::Lifetime(parameter) = parameter {
                                self.bound.push(parameter.lifetime.ident.clone());
                            }
                        }
                    }
                    let result = self.path(None, &bound.path);
                    self.bound.truncate(outer);
                    result?;
                }
                syn::TypeParamBound::Lifetime(lifetime) => self.lifetime(lifetime)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn lifetime(&mut self, lifetime: &syn::Lifetime) -> Result<()> {
        if lifetime.ident == "_" {
            self.elided += 1;
            return Ok(());
        }
        if self.bound.contains(&lifetime.ident) {
            return Ok(());
        }
        let region = resolve_lifetime(
            self.context.definitions,
            self.context.scope_path,
            lifetime,
            self.context.error_level,
        )?;
        // Erased is one of a `for<'a>` further out.
        if region != Region::Erased && !self.named.contains(&region) {
            self.named.push(region);
        }
        Ok(())
    }
}

/// Whether `type_` has a reference that does not say its lifetime, leaving aside what is
/// inside a function pointer or a trait object.
pub fn has_elided_lifetime(type_: &Type) -> bool {
    let mut count = Replace::new(|_| Region::Erased);
    count.map_type(type_);
    count.count > 0
}

/// Goes through the lifetimes of a type that belong to a signature -- of its references, and
/// the lifetime arguments of its structs, enums and unions -- replacing each erased one.
struct Replace<F, V> {
    /// The region for the erased one at this position, counting from zero.
    replacement: F,
    /// Called with every region that was there already.
    visit: V,
    count: u32,
}

impl<F: FnMut(u32) -> Region> Replace<F, fn(&Region)> {
    fn new(replacement: F) -> Self {
        Self {
            replacement,
            visit: |_| {},
            count: 0,
        }
    }

    fn visiting<V: FnMut(&Region)>(self, visit: V) -> Replace<F, V> {
        Replace {
            replacement: self.replacement,
            visit,
            count: self.count,
        }
    }
}

impl<F: FnMut(u32) -> Region, V: FnMut(&Region)> TypeMap for Replace<F, V> {
    fn map_type(&mut self, type_: &Type) -> Type {
        match type_ {
            // Their lifetimes are their own.
            Type::Fn(_) | Type::Dyn(_) => type_.clone(),
            _ => self.map_parts(type_),
        }
    }

    fn map_region(&mut self, region: &Region) -> Region {
        match region {
            Region::Erased => {
                let index = self.count;
                self.count += 1;
                (self.replacement)(index)
            }
            region => {
                (self.visit)(region);
                region.clone()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::type_::{FnType, RefType},
    };

    fn reference(region: Region, target: Type) -> Type {
        RefType::new(target, false).with_region(region).into()
    }

    fn erased(target: Type) -> Type {
        reference(Region::Erased, target)
    }

    fn region_of(type_: &Type) -> Region {
        match type_ {
            Type::Ref(reference) => reference.region().clone(),
            other => panic!("`{other}` is not a reference"),
        }
    }

    #[test]
    fn every_elided_argument_lifetime_is_its_own() {
        let nested = erased(erased(Type::U8));
        let Elided { arguments, .. } =
            elide_lifetimes(vec![nested, erased(Type::U8)], Type::UNIT, false);
        assert_eq!(region_of(&arguments[0]), Region::Anon(0));
        let Type::Ref(outer) = &arguments[0] else {
            unreachable!()
        };
        assert_eq!(region_of(outer.target()), Region::Anon(1));
        assert_eq!(region_of(&arguments[1]), Region::Anon(2));
    }

    #[test]
    fn written_lifetimes_are_kept() {
        let Elided {
            arguments,
            return_type,
        } = elide_lifetimes(
            vec![reference(Region::Static, Type::U8)],
            reference(Region::Static, Type::U8),
            false,
        );
        assert_eq!(region_of(&arguments[0]), Region::Static);
        assert_eq!(region_of(&return_type), Region::Static);
    }

    #[test]
    fn return_type_takes_the_only_argument_lifetime() {
        let Elided { return_type, .. } =
            elide_lifetimes(vec![erased(Type::U8), Type::U8], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Anon(0));

        // The only one, even if it is written twice.
        let static_ = reference(Region::Static, Type::U8);
        let Elided { return_type, .. } =
            elide_lifetimes(vec![static_.clone(), static_], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Static);
    }

    #[test]
    fn return_type_takes_the_receiver_lifetime() {
        let Elided { return_type, .. } = elide_lifetimes(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            true,
        );
        assert_eq!(region_of(&return_type), Region::Anon(0));
    }

    #[test]
    fn return_type_stays_erased_when_arguments_do_not_decide() {
        // Two lifetimes and no receiver.
        let Elided { return_type, .. } = elide_lifetimes(
            vec![erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            false,
        );
        assert_eq!(region_of(&return_type), Region::Erased);

        // No lifetime at all.
        let Elided { return_type, .. } = elide_lifetimes(vec![Type::U8], erased(Type::U8), false);
        assert_eq!(region_of(&return_type), Region::Erased);

        // A receiver taken by value does not decide either.
        let Elided { return_type, .. } = elide_lifetimes(
            vec![Type::U8, erased(Type::U8), erased(Type::U8)],
            erased(Type::U8),
            true,
        );
        assert_eq!(region_of(&return_type), Region::Erased);
    }

    #[test]
    fn lifetimes_of_a_function_pointer_are_not_the_signature_s() {
        let callback: Type = FnType::new(vec![erased(Type::U8)], Type::UNIT).into();
        let Elided {
            arguments,
            return_type,
        } = elide_lifetimes(vec![callback, erased(Type::U8)], erased(Type::U8), false);
        let Type::Fn(callback) = &arguments[0] else {
            unreachable!()
        };
        assert_eq!(region_of(&callback.arguments()[0]), Region::Erased);
        assert_eq!(region_of(&arguments[1]), Region::Anon(0));
        assert_eq!(region_of(&return_type), Region::Anon(0));
    }
}
