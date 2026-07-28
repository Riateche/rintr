use {
    crate::{
        ScopePath,
        analysis::{Block, Statement},
        context::InterpreterContext,
        definitions::FunctionDefinition,
        type_::Type,
    },
    anyhow::Context,
};

pub struct FunctionAnalysisContext<'a> {
    pub definition: &'a FunctionDefinition,
    pub interpreter: &'a InterpreterContext,
    pub had_progress: &'a mut bool,

    pub scope_path: &'a ScopePath,
    pub expected_return_type: Option<&'a Type>,
}

pub fn resolve_function(
    context: &InterpreterContext,
    function: &FunctionDefinition,
) -> anyhow::Result<()> {
    let mut had_progress = false;
    let mut context = FunctionAnalysisContext {
        interpreter: context,
        definition: function,
        scope_path: function.fn_scope_path(),
        expected_return_type: Some(function.fn_type().return_type()),
        had_progress: &mut had_progress,
    };

    let block = function
        .implementation()
        .block()
        .context("function has no body")?;

    let mut block = Block::new(block.clone())?;

    loop {
        *context.had_progress = false;
        let result = block.resolve(&mut context);
        if !*context.had_progress {
            // TODO: check that everything is inferred
            return result;
        }
    }
}
