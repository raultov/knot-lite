//! `explore_file`'s outline from a language server (P5-D15): the symbols of a
//! file that changed since the index (or is not indexed), matched back to the
//! indexed records so they keep their id, FQN and signature.

use async_lsp::lsp_types::SymbolKind;

use super::explore::{KindFamily, family_of};
use crate::index::load::LoadedIndex;
use crate::index::shard::ShardLine;
use crate::lsp::ops::TargetShape;
use crate::lsp::outline::OutlineSymbol;

/// One outline symbol and the indexed record it matched, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineRow {
    /// The symbol as the server reported it.
    pub symbol: OutlineSymbol,
    /// The record with the same name and family, nearest in line, if one exists.
    pub record: Option<usize>,
    /// Its first and last lines (1-based) by the index's convention
    /// ([`declaration_lines`]).
    pub lines: (usize, usize),
}

/// The lines (1-based) of `symbol` by the convention of the index and of
/// `find_callers`, the parser's: a server's range may start at the doc
/// comment or the attributes above the declaration (rust-analyzer, jdtls).
/// They are the lines of the innermost `fresh` record (a parse of the file
/// as it is now) with the symbol's name and family that holds the symbol's
/// name; without one, the name's line to the end of the server's range.
pub fn declaration_lines(symbol: &OutlineSymbol, fresh: &[ShardLine]) -> (usize, usize) {
    let name_line = symbol.selection_line0 as usize + 1;
    let family = symbol_family(symbol.kind);
    fresh
        .iter()
        .filter(|line| {
            line.name == symbol.name
                && family_of(&line.kind) == family
                && (line.l0..=line.l1).contains(&name_line)
        })
        .min_by_key(|line| (line.l1 - line.l0, line.l0))
        .map_or(
            (name_line, (symbol.last_line0 as usize + 1).max(name_line)),
            |line| (line.l0, line.l1),
        )
}

/// The explore family of a server symbol: types, callables, or other
/// (members, modules and the rest).
pub fn symbol_family(kind: SymbolKind) -> KindFamily {
    match kind {
        SymbolKind::CLASS
        | SymbolKind::STRUCT
        | SymbolKind::INTERFACE
        | SymbolKind::ENUM
        | SymbolKind::TYPE_PARAMETER => KindFamily::Types,
        SymbolKind::FUNCTION | SymbolKind::METHOD | SymbolKind::CONSTRUCTOR => {
            KindFamily::Callables
        }
        _ => KindFamily::Other,
    }
}

/// What a language server can be asked about a symbol (`None`: not asked).
pub fn symbol_shape(kind: SymbolKind) -> TargetShape {
    match kind {
        SymbolKind::FUNCTION => TargetShape::Callable,
        SymbolKind::METHOD | SymbolKind::CONSTRUCTOR => TargetShape::Method,
        SymbolKind::INTERFACE => TargetShape::InterfaceLike,
        SymbolKind::CLASS => TargetShape::ClassLike,
        SymbolKind::STRUCT | SymbolKind::ENUM | SymbolKind::TYPE_PARAMETER => TargetShape::TypeLike,
        SymbolKind::CONSTANT
        | SymbolKind::VARIABLE
        | SymbolKind::FIELD
        | SymbolKind::PROPERTY
        | SymbolKind::ENUM_MEMBER => TargetShape::ValueLike,
        _ => TargetShape::None,
    }
}

/// `lsp:<kind>` for a symbol that matched no indexed record (`lsp:method`).
pub fn symbol_kind_label(kind: SymbolKind) -> String {
    let name = match kind {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::ENUM_MEMBER => "enum_member",
        SymbolKind::STRUCT => "struct",
        SymbolKind::TYPE_PARAMETER => "type_parameter",
        _ => "symbol",
    };
    format!("lsp:{name}")
}

/// Match every symbol to the unused record of `file` with the same name and
/// family whose first line is nearest to the symbol's (ties: the earlier
/// record). Symbols are matched in the server's order; their lines come from
/// [`declaration_lines`] over `fresh`, the records of a parse of the file as
/// it is now (empty when there is none).
pub fn match_symbols(
    index: &LoadedIndex,
    file: Option<&str>,
    symbols: Vec<OutlineSymbol>,
    fresh: &[ShardLine],
) -> Vec<OutlineRow> {
    let mut free: Vec<usize> = file
        .and_then(|file| index.by_file.get(file))
        .map(|positions| {
            positions
                .iter()
                .copied()
                .filter(|&at| !index.records[at].line.is_tier1())
                .collect()
        })
        .unwrap_or_default();
    symbols
        .into_iter()
        .map(|symbol| {
            let family = symbol_family(symbol.kind);
            let lines = declaration_lines(&symbol, fresh);
            let best = free
                .iter()
                .enumerate()
                .filter(|(_, at)| {
                    let line = &index.records[**at].line;
                    line.name == symbol.name && family_of(&line.kind) == family
                })
                .min_by_key(|(_, at)| (index.records[**at].line.l0.abs_diff(lines.0), **at))
                .map(|(slot, _)| slot);
            let record = best.map(|slot| free.remove(slot));
            OutlineRow {
                symbol,
                record,
                lines,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::load::test_support::{entity, synthetic_index};

    fn symbol(name: &str, kind: SymbolKind, line0: u32) -> OutlineSymbol {
        OutlineSymbol {
            name: name.to_owned(),
            kind,
            first_line0: line0,
            last_line0: line0 + 2,
            selection_line0: line0,
            selection_col: 4,
            container: None,
        }
    }

    #[test]
    fn symbols_match_records_by_name_family_and_nearest_line() {
        let index = synthetic_index(
            vec![
                (
                    "src/a.rs",
                    entity("t", "rust_struct", "Widget", "a::Widget", (1, 5)),
                ),
                (
                    "src/a.rs",
                    entity("f1", "rust_function", "run", "a::run", (10, 12)),
                ),
                (
                    "src/a.rs",
                    entity("f2", "rust_function", "run", "b::run", (30, 32)),
                ),
            ],
            &[],
        );
        let rows = match_symbols(
            &index,
            Some("src/a.rs"),
            vec![
                symbol("Widget", SymbolKind::STRUCT, 2),
                symbol("run", SymbolKind::FUNCTION, 31),
                symbol("run", SymbolKind::FUNCTION, 14),
                symbol("Widget", SymbolKind::FUNCTION, 40),
                symbol("added", SymbolKind::FUNCTION, 50),
            ],
            &[],
        );
        let ids: Vec<Option<&str>> = rows
            .iter()
            .map(|row| row.record.map(|at| index.records[at].line.id.as_str()))
            .collect();
        assert_eq!(
            ids,
            vec![Some("t"), Some("f2"), Some("f1"), None, None],
            "nearest line, each record used once, family must agree"
        );
    }

    #[test]
    fn unindexed_file_matches_nothing() {
        let index = synthetic_index(vec![], &[]);
        let rows = match_symbols(
            &index,
            None,
            vec![symbol("x", SymbolKind::FUNCTION, 0)],
            &[],
        );
        assert_eq!(rows[0].record, None);
    }

    /// A symbol whose server range starts `above` lines over its name
    /// (0-based line `name0`) and ends at `last0`.
    fn ranged(name: &str, kind: SymbolKind, above: u32, name0: u32, last0: u32) -> OutlineSymbol {
        OutlineSymbol {
            first_line0: name0 - above,
            last_line0: last0,
            selection_line0: name0,
            ..symbol(name, kind, name0)
        }
    }

    /// The lines of a live outline follow the parser's convention, whatever
    /// the server's range covers (#40): a doc comment (rust-analyzer), a
    /// Javadoc over annotations (jdtls), nested and same-named symbols.
    #[test]
    fn outline_lines_follow_the_parser_not_the_server_range() {
        let fresh = [
            // `/// doc` on line 3, `pub fn summary` on line 4 (1-based).
            entity("s", "rust_function", "summary", "r::summary", (4, 9)),
            // Javadoc on 11–13, `@Override` on 14, `void run()` on 15.
            entity("r", "method", "run", "A.run", (14, 18)),
            // `impl Shape` 20–30 holding a method `area` 22–24; a free
            // function `area` 40–42.
            entity("i", "rust_impl", "Shape", "r::Shape", (20, 30)),
            entity("a1", "rust_method", "area", "r::Shape::area", (22, 24)),
            entity("a2", "rust_function", "area", "r::area", (40, 42)),
            // A type named like a function.
            entity("t", "rust_struct", "Widget", "r::Widget", (50, 52)),
        ];
        let cases = [
            (ranged("summary", SymbolKind::FUNCTION, 1, 3, 8), (4, 9)),
            (ranged("run", SymbolKind::METHOD, 4, 14, 17), (14, 18)),
            (ranged("area", SymbolKind::METHOD, 1, 21, 23), (22, 24)),
            (ranged("area", SymbolKind::FUNCTION, 2, 39, 41), (40, 42)),
            // No record of that family: the name's line to the range's end.
            (ranged("Widget", SymbolKind::FUNCTION, 1, 49, 51), (50, 52)),
            // No record holds the name (an added declaration).
            (ranged("added", SymbolKind::FUNCTION, 2, 60, 62), (61, 63)),
        ];
        for (symbol, expected) in &cases {
            assert_eq!(declaration_lines(symbol, &fresh), *expected, "{symbol:?}");
            assert_eq!(
                declaration_lines(symbol, &[]),
                (
                    symbol.selection_line0 as usize + 1,
                    symbol.last_line0 as usize + 1
                ),
                "without a parse: {symbol:?}"
            );
        }
        let index = synthetic_index(vec![], &[]);
        let symbols = cases.iter().map(|(symbol, _)| symbol.clone()).collect();
        let rows = match_symbols(&index, None, symbols, &fresh);
        let lines: Vec<(usize, usize)> = rows.iter().map(|row| row.lines).collect();
        let expected: Vec<(usize, usize)> = cases.iter().map(|(_, lines)| *lines).collect();
        assert_eq!(lines, expected);
    }

    #[test]
    fn symbol_kinds_map_to_families_shapes_and_labels() {
        assert_eq!(symbol_family(SymbolKind::INTERFACE), KindFamily::Types);
        assert_eq!(
            symbol_family(SymbolKind::CONSTRUCTOR),
            KindFamily::Callables
        );
        assert_eq!(symbol_family(SymbolKind::FIELD), KindFamily::Other);
        assert_eq!(symbol_shape(SymbolKind::METHOD), TargetShape::Method);
        assert_eq!(symbol_shape(SymbolKind::MODULE), TargetShape::None);
        assert_eq!(symbol_kind_label(SymbolKind::METHOD), "lsp:method");
        assert_eq!(
            symbol_kind_label(SymbolKind::ENUM_MEMBER),
            "lsp:enum_member"
        );
    }
}
