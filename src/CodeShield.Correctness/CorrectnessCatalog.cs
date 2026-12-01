namespace CodeShield.Abstractions;

/// <summary>One selected static-correctness rule. The evaluator ID is derived from the analyzer ID.</summary>
public sealed record CorrectnessRule(string Language, string AnalyzerId, string Detects, string OptionsJson = "[]")
{
    public string EvaluatorId => Language switch
    {
        Languages.CSharp => $"correctness.csharp.{AnalyzerId.ToLowerInvariant()}",
        Languages.TypeScript => $"correctness.typescript.{AnalyzerId[(AnalyzerId.LastIndexOf('/') + 1)..]}",
        Languages.Kotlin => $"correctness.kotlin.{KebabCase(AnalyzerId)}",
        Languages.Rust => $"correctness.rust.{AnalyzerId["clippy::".Length..].Replace('_', '-')}",
        _ => throw new InvalidOperationException($"No correctness evaluator ID convention for language '{Language}'."),
    };

    /// <summary>detekt rule IDs are PascalCase (<c>InvalidRange</c>); evaluator IDs use kebab case (<c>invalid-range</c>).</summary>
    private static string KebabCase(string pascal)
    {
        var builder = new System.Text.StringBuilder(pascal.Length + 8);
        for (var index = 0; index < pascal.Length; index++)
        {
            var character = pascal[index];
            if (char.IsUpper(character) && index > 0)
            {
                builder.Append('-');
            }

            builder.Append(char.ToLowerInvariant(character));
        }

        return builder.ToString();
    }
}

/// <summary>Single source of truth for the pinned correctness rule selection.</summary>
public static class CorrectnessCatalog
{
    public static IReadOnlyList<CorrectnessRule> All { get; } =
    [
        new(Languages.Rust, "clippy::almost_swapped", "Assignments that accidentally overwrite a value instead of swapping"),
        new(Languages.Rust, "clippy::await_holding_lock", "Holding a synchronous lock across an await"),
        new(Languages.Rust, "clippy::await_holding_refcell_ref", "Holding a RefCell borrow across an await"),
        new(Languages.Rust, "clippy::cast_slice_different_sizes", "Casting slice pointers between differently sized element types"),
        new(Languages.Rust, "clippy::invalid_regex", "Invalid regular expressions"),
        new(Languages.Rust, "clippy::iter_next_loop", "Looping over Iterator::next rather than the iterator"),
        new(Languages.Rust, "clippy::never_loop", "Loops that never iterate"),
        new(Languages.Rust, "clippy::out_of_bounds_indexing", "Statically out-of-bounds indexing"),
        new(Languages.Rust, "clippy::readonly_write_lock", "Taking a write lock for read-only access"),
        new(Languages.Rust, "clippy::size_of_in_element_count", "Byte sizes used where an element count is expected"),
        new(Languages.Rust, "clippy::suspicious_open_options", "Ambiguous truncation behavior when creating files"),
        new(Languages.Rust, "clippy::unused_io_amount", "Ignoring partial reads or writes"),
        new(Languages.CSharp, "CA2000", "Undisposed resources"),
        new(Languages.CSharp, "CA2011", "Recursive property setters"),
        new(Languages.CSharp, "CA2012", "Incorrect ValueTask use"),
        new(Languages.CSharp, "CA2013", "Value-type identity comparisons"),
        new(Languages.CSharp, "CA2014", "stackalloc in loops"),
        new(Languages.CSharp, "CA2016", "Dropped cancellation tokens"),
        new(Languages.CSharp, "CA2017", "Logging argument mismatch"),
        new(Languages.CSharp, "CA2018", "Incorrect byte counts in Buffer.BlockCopy"),
        new(Languages.CSharp, "CA2019", "Thread-static initialization"),
        new(Languages.CSharp, "CA2021", "Incompatible enumerable casts"),
        new(Languages.CSharp, "CA2022", "Unchecked partial stream reads"),
        new(Languages.CSharp, "CA2023", "Invalid log templates"),
        new(Languages.TypeScript, "@typescript-eslint/no-floating-promises",         "Unhandled promises",
                    """[{"allowForKnownSafeCalls":[],"allowForKnownSafePromises":[],"checkThenables":false,"ignoreIIFE":false,"ignoreVoid":false}]"""),
                new(Languages.TypeScript, "@typescript-eslint/no-misused-promises", "Promises used in inappropriate contexts",
                    """[{"checksConditionals":true,"checksSpreads":true,"checksVoidReturn":true}]"""),
                new(Languages.TypeScript, "@typescript-eslint/await-thenable", "Awaiting non-thenables",
                    """[{"allowMixedPromiseArrays":false}]"""),
                new(Languages.TypeScript, "array-callback-return", "Missing array callback returns",
                    """[{"allowImplicit":false,"allowVoid":false,"checkForEach":false}]"""),
        new(Languages.TypeScript, "for-direction", "for loop updates moving in the wrong direction"),
        new(Languages.TypeScript, "no-async-promise-executor", "Async promise executors"),
        new(Languages.TypeScript, "no-constant-binary-expression", "Suspicious constant binary expressions"),
        new(Languages.TypeScript, "no-dupe-else-if", "Duplicate conditions in an if/else-if chain"),
        new(Languages.TypeScript, "no-self-assign", "Self-assignment", """[{"props":true}]"""),
        new(Languages.TypeScript, "no-unsafe-finally", "Control flow in finally that can mask errors"),
        new(Languages.TypeScript, "no-unsafe-optional-chaining",         "Unsafe use of optional chaining",
                    """[{"disallowArithmeticOperators":false}]"""),
                new(Languages.TypeScript, "use-isnan", "Incorrect comparisons with NaN",
                    """[{"enforceForIndexOf":false,"enforceForSwitchCase":true}]"""),
        new(Languages.Kotlin, "EqualsAlwaysReturnsTrueOrFalse", "equals() that always returns the same result", "{}"),
        new(Languages.Kotlin, "EqualsWithHashCodeExist", "equals() and hashCode() not overridden together", "{}"),
        new(Languages.Kotlin, "ExceptionRaisedInUnexpectedLocation", "Exceptions thrown from equals, finalize, hashCode or toString",
            """{"methodNames":["equals","finalize","hashCode","toString"]}"""),
        new(Languages.Kotlin, "ExplicitGarbageCollectionCall", "Explicit garbage collector calls", "{}"),
        new(Languages.Kotlin, "InvalidRange", "Ranges that contain no elements", "{}"),
        new(Languages.Kotlin, "IteratorHasNextCallsNextMethod", "Iterator.hasNext() that calls next()", "{}"),
        new(Languages.Kotlin, "IteratorNotThrowingNoSuchElementException", "Iterator.next() that does not throw NoSuchElementException", "{}"),
        new(Languages.Kotlin, "ThrowingExceptionFromFinally", "Exceptions thrown from finally blocks", "{}"),
        new(Languages.Kotlin, "UnconditionalJumpStatementInLoop", "Loops that unconditionally jump out on the first iteration", "{}"),
        new(Languages.Kotlin, "UselessPostfixExpression", "Postfix increments or decrements whose result is lost", "{}"),
        new(Languages.Kotlin, "WrongEqualsTypeParameter", "equals() overloads that do not take Any?", "{}"),
    ];

    public static ICorrectnessSelection Pinned { get; } = new CorrectnessSelection(All);
}

