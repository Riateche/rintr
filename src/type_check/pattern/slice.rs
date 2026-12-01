use {
    crate::{
        bail,
        definitions::{ConstParameterValue, SubstitutionContext},
        error::{Context, Error, ErrorId, ErrorLevel, Result, unsupported},
        execution::{ExecutionContext, MemoryRef, Place, Projection},
        type_::{ArrayType, Type},
        type_check::{
            check::{Checker, display_type},
            context::AnalysisContext,
            pattern::{
                BindingMode, Pattern, PatternKind, is_undetermined, new_binding::NewBindingPattern,
                pattern_form_mismatch,
            },
        },
    },
    serde::{Deserialize, Serialize},
    std::sync::Arc,
    syn::spanned::Spanned,
};

/// `[a, b]`, `[first, .., last]`, `[head, tail @ ..]`: matches an array or a slice element by
/// element.
#[derive(derive_more::Debug, Clone, Serialize, Deserialize)]
pub struct SlicePattern {
    pub elements: Vec<Pattern>,
    /// Position of the `..` or `name @ ..` element. It stands for however many elements the
    /// patterns around it leave over; without one, the pattern fixes the length.
    rest_index: Option<usize>,
    #[serde(with = "serde_rc")]
    #[debug(skip)]
    pub syn_repr: Arc<syn::PatSlice>,
}

/// Whether `pattern` is `..` or `name @ ..`.
fn is_rest(pattern: &Pattern) -> bool {
    match pattern.kind() {
        PatternKind::Rest(_) => true,
        PatternKind::NewBinding(binding) => binding
            .subpattern()
            .is_some_and(|subpattern| matches!(subpattern.kind(), PatternKind::Rest(_))),
        _ => false,
    }
}

impl SlicePattern {
    pub fn new(syn_repr: syn::PatSlice, context: &mut AnalysisContext<'_>) -> Result<Self> {
        let elements = syn_repr
            .elems
            .iter()
            .cloned()
            .map(|p| Pattern::new(p, context))
            .collect::<Result<Vec<_>>>()?;
        let mut rest_index = None;
        for (index, element) in elements.iter().enumerate() {
            if !is_rest(element) {
                continue;
            }
            if rest_index.is_some() {
                bail!(Error::new(
                    ErrorId::InvalidPattern,
                    &element.syn_repr.span(),
                    "`..` can only be used once per slice pattern",
                    "second `..`",
                    context.error_level,
                ));
            }
            rest_index = Some(index);
        }
        Ok(Self {
            elements,
            rest_index,
            syn_repr: Arc::new(syn_repr),
        })
    }

    /// The `..` or `name @ ..` element, if there is one.
    fn rest(&self) -> Option<&Pattern> {
        self.rest_index.map(|index| &self.elements[index])
    }

    /// The binding of a `name @ ..` element.
    fn rest_binding(&self) -> Option<&NewBindingPattern> {
        match self.rest()?.kind() {
            PatternKind::NewBinding(binding) => Some(binding),
            _ => None,
        }
    }

    /// The patterns that each match one element: everything but the rest element.
    fn items(&self) -> impl Iterator<Item = &Pattern> + Clone {
        let rest_index = self.rest_index;
        self.elements
            .iter()
            .enumerate()
            .filter(move |(index, _)| Some(*index) != rest_index)
            .map(|(_, element)| element)
    }

    /// How many elements the pattern asks for: exactly this many without a rest element, at
    /// least this many with one.
    fn item_count(&self) -> usize {
        self.elements.len() - usize::from(self.rest_index.is_some())
    }

    /// How many item patterns follow the rest element. They match the last elements of the
    /// value, whatever its length.
    fn suffix_len(&self) -> usize {
        self.rest_index
            .map_or(0, |rest_index| self.elements.len() - rest_index - 1)
    }

    /// The index of the element the pattern at `position` matches in a value of `length`
    /// elements. `None` for the rest element, which matches a range.
    fn element_index(&self, position: usize, length: usize) -> Option<usize> {
        if let Some(rest_index) = self.rest_index {
            if position == rest_index {
                return None;
            }
            if position > rest_index {
                return (length + position).checked_sub(self.elements.len());
            }
        }
        // The element is to the left of the rest pattern, or there is no rest pattern at all.
        Some(position)
    }

    /// Report a matched type this pattern can never fit.
    ///
    /// Runs before the elements are resolved: the pass that reports errors stops at the first
    /// one, and an element that got no type because of the misfit would fail first, with a
    /// message that says nothing about the cause.
    fn check_matched_type(
        &self,
        error_level: ErrorLevel,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        match self_type {
            Type::Array(array) => {
                // Which elements exist is only known per instantiation, which is too late
                // to say what the pattern binds.
                if array.length().is_param() {
                    bail!(Error::new(
                        ErrorId::InvalidPattern,
                        &self.syn_repr,
                        "cannot pattern-match on an array without a fixed length",
                        format!("the matched value has type `{self_type}`"),
                        error_level,
                    ));
                }
                // A length that is not inferred yet is left to a later pass.
                let Some(length) = array.length_value() else {
                    return Ok(());
                };
                let item_count = self.item_count();
                let len_is_valid = if self.rest_index.is_some() {
                    length >= item_count
                } else {
                    length == item_count
                };
                if !len_is_valid {
                    let at_least = if self.rest_index.is_some() {
                        "at least "
                    } else {
                        ""
                    };
                    let elements = if item_count == 1 {
                        "element"
                    } else {
                        "elements"
                    };
                    bail!(Error::new(
                        ErrorId::TypeMismatch,
                        &self.syn_repr,
                        format!(
                            "pattern requires {at_least}{item_count} {elements} but array has {length}"
                        ),
                        format!("the matched value has type `{self_type}`"),
                        error_level,
                    ));
                }
                Ok(())
            }
            Type::Slice(_) => {
                // Length will be checked at execution stage, not here.
                if let Some(rest) = self.rest()
                    && let Some(binding) = self.rest_binding()
                    && binding.mode_under(mode) == Some(BindingMode::Move)
                {
                    bail!(Error::new(
                        ErrorId::InvalidPattern,
                        &rest.syn_repr.span(),
                        format!("cannot bind a value of type `{self_type}` by value"),
                        "the size is not known; consider using `ref`",
                        error_level,
                    ));
                }
                Ok(())
            }
            // Not known yet. A later pass sees the type of the matched value; if none does,
            // whoever equalizes this pattern's type reports that it cannot be inferred.
            _ => {
                if is_undetermined(self_type) {
                    Ok(())
                } else {
                    bail!(pattern_form_mismatch(
                        "a slice pattern",
                        self_type,
                        &self.syn_repr,
                        error_level
                    ))
                }
            }
        }
    }

    /// The rule of the [single-pass checker](crate::type_check::check): `matched` is the
    /// type of the value the pattern is matched with, behind the references the pattern
    /// looks through.
    ///
    /// Whether that is an array or a slice, and how long an array is, decides what the
    /// elements and the `..` are, so it has to be known here.
    pub fn check(
        &mut self,
        checker: &mut Checker<'_>,
        matched: &Type,
        mode: BindingMode,
    ) -> Result<()> {
        let span = self.syn_repr.span();
        let known = checker.resolve_if_possible(matched)?;
        if known.is_unknown() && checker.irrefutable_let && self.rest_index.is_none() {
            // A pattern that always has to match and names every element can only be
            // matched with an array of that many elements.
            let array = ArrayType::new(
                checker.fresh_type(&span),
                ConstParameterValue::from_usize(self.item_count()),
            );
            checker.unify(&known, &array.into(), &span)?;
        }
        let matched = checker.structurally_resolve(matched, &span, "a slice pattern")?;
        let mut matched = checker.table.resolve(&matched);
        if let Type::Array(array) = &matched
            && self.rest_index.is_none()
            && array.length_value().is_none()
            && !array.length().is_param()
        {
            // Without `..` the pattern says how long the array is.
            let expected = ArrayType::new(
                array.item().clone(),
                ConstParameterValue::from_usize(self.item_count()),
            );
            checker.unify(&matched, &expected.into(), &span)?;
            matched = checker.table.resolve(&matched);
        }
        self.check_matched_type(Checker::ERROR_LEVEL, &matched, Some(mode))?;
        let (item_type, rest_type) = match &matched {
            Type::Array(array) => {
                let Some(length) = array.length_value() else {
                    bail!(Error::new(
                        ErrorId::CannotInferType,
                        &self.syn_repr,
                        "type annotations needed: the length of the array must be known \
                         for a slice pattern with `..`",
                        format!("the matched value has type `{}`", display_type(&matched)),
                        Checker::ERROR_LEVEL,
                    ));
                };
                // What `..` stands for is an array too, shorter by the items around it.
                let rest_type = ArrayType::new(
                    array.item().clone(),
                    ConstParameterValue::from_usize(length.saturating_sub(self.item_count())),
                );
                (array.item().clone(), rest_type.into())
            }
            // The rest of a slice is a slice.
            Type::Slice(slice) => (slice.item().clone(), matched.clone()),
            _ => bail!(Checker::ERROR_LEVEL, "slice pattern matched a non-array"),
        };
        let rest_index = self.rest_index;
        for (index, element) in self.elements.iter_mut().enumerate() {
            if Some(index) == rest_index {
                element.check(checker, &rest_type, mode)?;
            } else {
                element.check(checker, &item_type, mode)?;
            }
        }
        Ok(())
    }

    pub fn resolve(
        &mut self,
        context: &mut AnalysisContext<'_>,
        self_type: &Type,
        mode: Option<BindingMode>,
    ) -> Result<()> {
        self.check_matched_type(context.error_level, self_type, mode)?;
        for element in &mut self.elements {
            element.resolve(context, mode)?;
        }
        let span = self.syn_repr.span();

        // Every item has the one item type, whether or not the matched type is known yet.
        let mut items_iter = self.items();
        if let Some(first) = items_iter.next() {
            for item in items_iter {
                context.equalize_types(
                    &item.type_,
                    &item.syn_repr.span(),
                    &first.type_,
                    Some(&first.syn_repr.span()),
                )?;
            }
        }

        let item_type = match self_type {
            Type::Array(array) => array.item(),
            Type::Slice(slice) => slice.item(),
            _ => return Ok(()),
        };
        for item in self.items() {
            context.equalize_types(&item.type_, &item.syn_repr.span(), item_type, Some(&span))?;
        }
        match (self_type, self.rest()) {
            // Without `..` the pattern says how long the array is.
            (Type::Array(_), None) => {
                let expected = ArrayType::new(
                    item_type.clone(),
                    ConstParameterValue::from_usize(self.item_count()),
                );
                context.equalize_types(&expected.into(), &span, self_type, None)?;
            }
            // What `..` stands for is an array too, shorter by the items around it.
            (Type::Array(array), Some(rest)) => {
                if let Some(rest_length) = array
                    .length_value()
                    .and_then(|length| length.checked_sub(self.item_count()))
                {
                    let rest_type = ArrayType::new(
                        item_type.clone(),
                        ConstParameterValue::from_usize(rest_length),
                    );
                    context.equalize_types(
                        &rest.type_,
                        &rest.syn_repr.span(),
                        &rest_type.into(),
                        None,
                    )?;
                }
            }
            // The rest of a slice is a slice.
            (_, Some(rest)) => {
                context.equalize_types(&rest.type_, &rest.syn_repr.span(), self_type, None)?;
            }
            (_, None) => {}
        }
        Ok(())
    }

    /// `value_type` is where the length comes from: `[T; n]` for an array, and also for a
    /// slice, whose length moved into the type when the reference to it was followed.
    pub fn match_value(
        &self,
        place: &Place,
        value: &MemoryRef,
        value_type: &Type,
        context: &mut ExecutionContext<'_, '_>,
    ) -> Result<bool> {
        let layout = value_type.memory_layout(context.definitions)?;
        let layout = layout
            .kind
            .as_array()
            .context(ErrorLevel::Detailed, "slice pattern matched a non-array")?;
        let item_size = layout
            .item_layout
            .size
            .context(ErrorLevel::Detailed, "unsized item in slice pattern")?;
        let length = match layout.len {
            Some(length) => length,
            // A slice that is the last field of a struct is not reached through a reference
            // of its own, so all there is to go by is how much memory it takes.
            None if layout.stride > 0 => value.len() / layout.stride,
            None => bail!(unsupported(
                &self.syn_repr,
                "slice pattern for an unsized field with zero-sized elements",
                context.error_level
            )),
        };
        let item_count = self.item_count();
        if length < item_count || (self.rest_index.is_none() && length != item_count) {
            return Ok(false);
        }

        for (position, element) in self.elements.iter().enumerate() {
            if let Some(index) = self.element_index(position, length) {
                let offset = layout.stride * index;
                let item_value = value.slice(offset..offset + item_size)?;
                let item_place = place.clone().project(Projection::unnamed_field(index));
                if !element.match_value(&item_place, &item_value, &layout.item_type, context)? {
                    return Ok(false);
                }
            } else if let PatternKind::NewBinding(binding) = element.kind() {
                let range = position..length - self.suffix_len();
                let memory = value.slice(layout.stride * range.start..layout.stride * range.end)?;
                binding.bind_subslice(
                    &element.type_,
                    &layout.item_type,
                    range,
                    place,
                    &memory,
                    context,
                )?;
            }
        }
        Ok(true)
    }

    /// See [`Pattern::for_each_consumed_place`]. `self_type` is the type of the pattern.
    pub fn for_each_consumed_place(
        &self,
        self_type: &Type,
        base: &Place,
        f: &mut impl FnMut(&Place, &Type),
    ) {
        // Only an array can be moved out of: a slice is always behind a reference. Elements
        // before `..` are still walked for a slice, since their index needs no length.
        let array = self_type.as_array();
        let length = array.and_then(ArrayType::length_value);
        for (position, element) in self.elements.iter().enumerate() {
            if self.rest_index == Some(position) {
                // `rest @ ..` moves every element it covers.
                if let (Some(array), Some(length), Some(binding)) =
                    (array, length, self.rest_binding())
                    && !binding.is_by_ref()
                {
                    for index in position..length.saturating_sub(self.suffix_len()) {
                        let place = base.clone().project(Projection::unnamed_field(index));
                        f(&place, array.item());
                    }
                }
                continue;
            }
            let index = if let Some(rest_index) = self.rest_index
                && position > rest_index
            {
                length.and_then(|length| self.element_index(position, length))
            } else {
                Some(position)
            };
            if let Some(index) = index {
                let place = base.clone().project(Projection::unnamed_field(index));
                element.for_each_consumed_place(&place, f);
            }
        }
    }

    pub fn substitute_params(&self, context: SubstitutionContext<'_>) -> Result<Self> {
        Ok(Self {
            elements: self
                .elements
                .iter()
                .map(|element| element.substitute_params(context))
                .collect::<Result<Vec<_>>>()?,
            rest_index: self.rest_index,
            syn_repr: self.syn_repr.clone(),
        })
    }
}
