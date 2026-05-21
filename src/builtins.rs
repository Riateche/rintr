use {
    crate::{
        method::{Method, MethodKind::Builtin},
        type_::Type,
        value::BoolValue,
    },
    proc_macro2::Span,
    std::rc::Rc,
    syn::Ident,
};

pub fn builtin_methods() -> Vec<Method> {
    let method1 = Method {
        receiver_type: Type::Bool,
        name: Ident::new("eq", Span::call_site()),
        arguments: vec![Type::Bool],
        return_type: Type::Bool,
        kind: Builtin(Rc::new(|args| {
            assert_eq!(args.len(), 2);
            let a = args[0]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            let b = args[1]
                .downcast_ref::<BoolValue>()
                .expect("value type mismatch");
            Box::new(BoolValue(a.0 == b.0))
        })),
    };
    vec![method1]
}
