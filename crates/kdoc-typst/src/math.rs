//! Offline MiTeX 0.2.7 LaTeX subset validator mirroring `transfer/typst/math.go`.

const MAX_MATH_LATEX_LEN: usize = 8192;
const MAX_MATH_NESTING_DEPTH: usize = 32;

const UNSUPPORTED_MATH_COMMANDS: &[&str] = &[
    "def", "gdef", "edef", "xdef", "let", "newcommand", "renewcommand", "providecommand",
    "DeclareMathOperator", "newenvironment", "renewenvironment", "usepackage", "documentclass",
    "input", "include", "catcode", "makeatletter", "makeatother", "write", "read", "openin",
    "openout", "loop", "repeat", "expandafter", "csname", "endcsname", "tikz", "includegraphics",
    "href", "url", "footnote", "cite", "ref", "eqref", "label", "section", "subsection",
    "subsubsection", "chapter", "part", "figure", "table", "tabular", "itemize", "enumerate",
    "quote", "abstract", "verbatim", "lstinline",
];

const UNSUPPORTED_MATH_ENVS: &[&str] = &[
    "tikzpicture", "pgfpicture", "circuitikz", "pspicture", "algorithm", "algorithmic",
    "verbatim", "lstlisting", "minted", "figure", "table", "tabular", "itemize", "enumerate",
    "quote", "abstract", "document",
];

const SUPPORTED_MATH_COMMANDS: &[&str] = &[
    // Delimiters & spacing
    "left", "right", "middle", "big", "Big", "bigg", "Bigg", "bigl", "Bigl", "biggl", "Biggl",
    "bigr", "Bigr", "biggr", "Biggr", "bigm", "Bigm", "biggm", "Biggm", "lbrace", "rbrace",
    "lbrack", "rbrack", "lparen", "rparen", "langle", "rangle", "lceil", "rceil", "lfloor",
    "rfloor", "lgroup", "rgroup", "ulcorner", "urcorner", "llcorner", "lrcorner", "llbracket",
    "rrbracket", "vert", "Vert", "backslash", "quad", "qquad", "enspace", "hspace", "vspace",
    "thickspace", "medspace", "thinspace", "negthinspace", "negmedspace", "negthickspace",
    "nobreakspace", "newline", "phantom", "hphantom", "vphantom", "smash",
    // Environments
    "begin", "end",
    // Greek lowercase & uppercase
    "alpha", "beta", "gamma", "delta", "epsilon", "varepsilon", "zeta", "eta", "theta",
    "vartheta", "iota", "kappa", "varkappa", "lambda", "mu", "nu", "xi", "omicron", "pi",
    "varpi", "rho", "varrho", "sigma", "varsigma", "tau", "upsilon", "phi", "varphi", "chi",
    "psi", "omega", "varbeta", "digamma", "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta",
    "Eta", "Theta", "Iota", "Kappa", "Lambda", "Mu", "Nu", "Xi", "Omicron", "Pi", "Rho", "Sigma",
    "Tau", "Upsilon", "Phi", "Chi", "Psi", "Omega",
    // Fractions, binomials, roots, limits, operators
    "frac", "dfrac", "tfrac", "cfrac", "over", "atop", "binom", "dbinom", "tbinom", "choose",
    "brace", "brack", "sqrt", "surd", "limits", "nolimits", "displaystyle", "textstyle",
    "scriptstyle", "scriptscriptstyle", "sum", "prod", "coprod", "int", "iint", "iiint", "oint",
    "oiint", "oiiint", "intop", "bigcup", "bigcap", "bigsqcup", "bigvee", "bigwedge", "bigoplus",
    "bigotimes", "bigodot", "biguplus", "bigcirc", "bigplus", "bigtimes", "bigdot", "sin", "cos",
    "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth",
    "log", "ln", "lg", "exp", "lim", "limsup", "liminf", "sup", "inf", "max", "min", "arg",
    "det", "dim", "gcd", "hom", "ker", "Pr", "deg", "mod", "bmod", "pmod", "pod", "tg", "ctg",
    "operatorname", "operatornamewithlimits", "mathop", "mathbin", "mathrel", "mathopen",
    "mathclose", "mathpunct", "mathord", "mathinner", "stackrel", "overset", "underset",
    "substack", "subarray",
    // Accents & decorations
    "hat", "widehat", "tilde", "widetilde", "bar", "overline", "underline", "underbar", "vec",
    "dot", "ddot", "dddot", "ddddot", "acute", "grave", "breve", "check", "widecheck", "mathring",
    "overleftarrow", "overrightarrow", "overleftrightarrow", "overleftharpoon", "overrightharpoon",
    "overgroup", "undergroup", "overlinesegment", "cancel", "bcancel", "xcancel", "sout", "boxed",
    // Text & fonts & colors
    "text", "textbf", "textit", "textrm", "texttt", "textsf", "textmd", "textnormal", "textup",
    "emph", "mathrm", "mathbf", "mathit", "mathbb", "mathcal", "mathfrak", "mathsf", "mathtt",
    "mathscr", "mathnormal", "bm", "bold", "boldsymbol", "pmb", "Bbb", "hbox", "mbox", "fbox",
    "raisebox", "mathclap", "color", "textcolor", "colorbox",
    // Binary operators, relations, logic, set theory
    "times", "div", "cdot", "cdotp", "cdots", "ldots", "vdots", "ddots", "dots", "dotsb", "dotsc",
    "dotsi", "dotsm", "dotso", "mathellipsis", "pm", "mp", "ast", "star", "circ", "bullet",
    "sdot", "amalg", "wr", "oplus", "ominus", "otimes", "oslash", "odot", "uplus", "sqcap",
    "sqcup", "vee", "lor", "wedge", "land", "doublecap", "doublecup", "cap", "cup", "setminus",
    "smallsetminus", "ltimes", "rtimes", "bowtie", "Join", "intercal", "barwedge",
    "doublebarwedge", "veebar", "boxdot", "boxminus", "boxplus", "boxtimes", "leq", "le", "geq",
    "ge", "neq", "ne", "approx", "equiv", "sim", "simeq", "cong", "asymp", "propto", "ll", "gg",
    "lll", "llless", "ggg", "gggtr", "prec", "preceq", "succ", "succeq", "preccurlyeq",
    "succcurlyeq", "nleq", "ngeq", "nless", "ngtr", "ncong", "nsim", "nprec", "nsucc", "npreceq",
    "nsucceq", "lesssim", "gtrsim", "lessapprox", "gtrapprox", "lessdot", "gtrdot", "lessgtr",
    "gtrless", "lesseqgtr", "gtreqless", "subseteq", "supseteq", "subset", "supset", "subseteqq",
    "supseteqq", "subsetneq", "supsetneq", "subsetneqq", "supsetneqq", "nsubseteq", "nsupseteq",
    "sqsubset", "sqsubseteq", "sqsupset", "sqsupseteq", "in", "notin", "isin", "ni", "notni",
    "owns", "not", "forall", "exists", "exist", "nexists", "neg", "lnot", "top", "bot", "perp",
    "parallel", "nparallel", "shortparallel", "mid", "nmid", "models", "vdash", "vDash", "Vdash",
    "Vvdash", "nvdash", "nvDash", "nVdash", "nVDash", "dashv", "because", "therefore", "doteq",
    "doteqdot", "Doteq", "eqcirc", "circeq", "triangleq", "risingdotseq", "fallingdotseq",
    "coloneq", "coloneqq", "colonequals", "eqcolon", "eqqcolon", "Coloneq", "Coloneqq", "Eqcolon",
    "Eqqcolon", "vcentcolon", "ratio",
    // Arrows
    "to", "gets", "rightarrow", "leftarrow", "leftrightarrow", "Rightarrow", "Leftarrow",
    "Leftrightarrow", "longrightarrow", "longleftarrow", "longleftrightarrow", "Longrightarrow",
    "Longleftarrow", "Longleftrightarrow", "mapsto", "longmapsto", "implies", "impliedby", "iff",
    "leadsto", "uparrow", "downarrow", "updownarrow", "Uparrow", "Downarrow", "Updownarrow",
    "nearrow", "searrow", "swarrow", "nwarrow", "hookleftarrow", "hookrightarrow",
    "rightharpoonup", "rightharpoondown", "leftharpoonup", "leftharpoondown",
    "rightleftharpoons", "leftrightharpoons", "rightarrowtail", "leftarrowtail",
    "twoheadrightarrow", "twoheadleftarrow", "nleftarrow", "nrightarrow", "nleftrightarrow",
    "nLeftarrow", "nRightarrow", "nLeftrightarrow", "larr", "rarr", "harr", "uarr", "darr",
    "lrarr", "Larr", "Rarr", "Harr", "Uarr", "Darr", "Lrarr",
    // Symbols & constants
    "infty", "infin", "partial", "nabla", "hbar", "hslash", "ell", "imath", "jmath", "aleph",
    "alef", "beth", "gimel", "daleth", "wp", "weierp", "Re", "Im", "real", "reals", "Reals",
    "Complex", "natnums", "cnums", "emptyset", "varnothing", "empty", "angle", "measuredangle",
    "sphericalangle", "degree", "prime", "backprime", "triangle", "triangledown", "triangleleft",
    "triangleright", "vartriangle", "square", "blacksquare", "lozenge", "blacklozenge", "diamond",
    "Diamond", "Box", "checkmark", "sharp", "flat", "natural", "mho", "Finv", "Game",
    "clubsuit", "diamondsuit", "heartsuit", "spadesuit", "dag", "ddag", "dagger", "ddagger", "bra",
    "ket", "braket", "set", "Bra", "Ket", "Braket", "Set", "N", "Z", "Q", "R", "AA", "AE", "O",
    "OE", "S", "P", "H", "aa", "ae", "o", "oe", "ss", "i", "j", "r", "u", "v", "lt", "gt",
    "colon", "And",
    // Matrices & alignment environments
    "matrix", "pmatrix", "bmatrix", "Bmatrix", "vmatrix", "Vmatrix", "smallmatrix", "cases",
    "rcases", "align", "aligned", "alignedat", "gather", "gathered", "split", "array", "equation",
];

const SUPPORTED_MATH_ENVS: &[&str] = &[
    "matrix", "pmatrix", "bmatrix", "Bmatrix", "vmatrix", "Vmatrix", "smallmatrix", "cases",
    "rcases", "align", "aligned", "alignedat", "gather", "gathered", "split", "array", "equation",
    "subarray",
];

fn is_single_char_escape(ch: char) -> bool {
    matches!(
        ch,
        '{' | '}' | '%' | '&' | '$' | '#' | '_' | '\\' | ',' | ';' | ':' | '!' | ' ' | '|' | '/'
    )
}

/// Validates that a LaTeX math expression stays within the safe MiTeX 0.2.7 subset.
/// Returns `Ok(())` when supported, or `Err(reason)` so callers degrade cleanly.
pub fn is_supported_mitex_latex(latex: &str) -> Result<(), String> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err("empty math expression".to_string());
    }
    if trimmed.len() > MAX_MATH_LATEX_LEN {
        return Err(format!("math expression exceeds {MAX_MATH_LATEX_LEN} bytes"));
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut brace_depth = 0isize;
    let mut env_stack: Vec<String> = Vec::new();
    let mut left_count = 0isize;
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '$' => return Err("unescaped dollar delimiter inside math".to_string()),
            '{' => {
                brace_depth += 1;
                if brace_depth as usize > MAX_MATH_NESTING_DEPTH {
                    return Err("math nesting depth exceeds limit".to_string());
                }
                i += 1;
            }
            '}' => {
                brace_depth -= 1;
                if brace_depth < 0 {
                    return Err("unbalanced closing brace".to_string());
                }
                i += 1;
            }
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err("trailing backslash".to_string());
                }
                let next = chars[i + 1];
                if next == '\\' {
                    i += 2;
                    continue;
                }
                if !next.is_alphabetic() {
                    if !is_single_char_escape(next) {
                        return Err(format!("unsupported backslash escape \\{next}"));
                    }
                    i += 2;
                    continue;
                }
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_alphabetic() {
                    j += 1;
                }
                let cmd: String = chars[i + 1..j].iter().collect();
                if UNSUPPORTED_MATH_COMMANDS.contains(&cmd.as_str()) {
                    return Err(format!("unsupported macro \\{cmd}"));
                }
                if !SUPPORTED_MATH_COMMANDS.contains(&cmd.as_str()) {
                    return Err(format!("unknown or unsupported macro \\{cmd}"));
                }
                match cmd.as_str() {
                    "left" => left_count += 1,
                    "right" => {
                        left_count -= 1;
                        if left_count < 0 {
                            return Err("unmatched \\right delimiter".to_string());
                        }
                    }
                    "begin" | "end" => {
                        let Some((env_name, next_idx)) = read_braced_ident(&chars, j) else {
                            return Err(format!("malformed \\{cmd} environment"));
                        };
                        let env_base = env_name.strip_suffix('*').unwrap_or(&env_name);
                        if UNSUPPORTED_MATH_ENVS.contains(&env_base)
                            || !SUPPORTED_MATH_ENVS.contains(&env_base)
                        {
                            return Err(format!("unsupported environment {env_name:?}"));
                        }
                        if cmd == "begin" {
                            env_stack.push(env_name);
                            if env_stack.len() > MAX_MATH_NESTING_DEPTH {
                                return Err("environment nesting depth exceeds limit".to_string());
                            }
                        } else {
                            match env_stack.pop() {
                                Some(open) if open == env_name => {}
                                _ => return Err(format!("mismatched \\end{{{env_name}}}")),
                            }
                        }
                        i = next_idx;
                        continue;
                    }
                    _ => {}
                }
                i = j;
            }
            _ => i += 1,
        }
    }

    if brace_depth != 0 {
        return Err("unclosed brace in math expression".to_string());
    }
    if left_count != 0 {
        return Err("unmatched \\left/\\right delimiter".to_string());
    }
    if let Some(open) = env_stack.last() {
        return Err(format!("unclosed environment {open:?}"));
    }
    Ok(())
}

/// Converts a LaTeX math expression into native Typst math markup using the
/// Rust `mitex` crate, without requiring the `@preview/mitex` package cache or
/// the legacy manual command allowlist.
///
/// Only structural DoS bounds and dangerous TeX macro/file-IO directives are
/// blocked; any conversion error or (under `embed-compiler`) Typst syntax error
/// returns `Err(reason)` so callers degrade cleanly to monospace text.
#[cfg(feature = "native-mitex")]
pub fn translate_latex_to_typst_math(latex: &str) -> Result<String, String> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err("empty math expression".to_string());
    }
    if trimmed.len() > MAX_MATH_LATEX_LEN {
        return Err(format!("math expression exceeds {MAX_MATH_LATEX_LEN} bytes"));
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut brace_depth = 0isize;
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '$' => return Err("unescaped dollar delimiter inside math".to_string()),
            '{' => {
                brace_depth += 1;
                if brace_depth as usize > MAX_MATH_NESTING_DEPTH {
                    return Err("math nesting depth exceeds limit".to_string());
                }
                i += 1;
            }
            '}' => {
                brace_depth -= 1;
                if brace_depth < 0 {
                    return Err("unbalanced closing brace".to_string());
                }
                i += 1;
            }
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err("trailing backslash".to_string());
                }
                let next = chars[i + 1];
                if next.is_alphabetic() {
                    let mut j = i + 1;
                    while j < chars.len() && chars[j].is_alphabetic() {
                        j += 1;
                    }
                    let cmd: String = chars[i + 1..j].iter().collect();
                    if UNSUPPORTED_MATH_COMMANDS.contains(&cmd.as_str()) {
                        return Err(format!("unsupported macro \\{cmd}"));
                    }
                    if (cmd == "begin" || cmd == "end")
                        && let Some((env_name, next_idx)) = read_braced_ident(&chars, j)
                    {
                        let env_base = env_name.strip_suffix('*').unwrap_or(&env_name);
                        if UNSUPPORTED_MATH_ENVS.contains(&env_base) {
                            return Err(format!("unsupported environment {env_name:?}"));
                        }
                        i = next_idx;
                        continue;
                    }
                    i = j;
                } else {
                    i += 2;
                }
            }
            _ => i += 1,
        }
    }
    if brace_depth != 0 {
        return Err("unclosed brace in math expression".to_string());
    }

    let converted = mitex::convert_math(trimmed, None)?;
    if converted.trim().is_empty() {
        return Err("mitex produced empty output".to_string());
    }
    for forbidden in ["#import", "#include", "#eval", "#read", "#panic"] {
        if converted.contains(forbidden) {
            return Err(format!("translated math contains forbidden directive {forbidden}"));
        }
    }

    #[cfg(feature = "embed-compiler")]
    {
        let root = typst::syntax::parse_math(&converted);
        if root.diagnosis().errors {
            let (errors, _) = root.errors_and_warnings();
            let detail = errors
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("invalid translated typst math: {detail}"));
        }
    }

    Ok(converted)
}

fn read_braced_ident(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut k = start;
    while k < chars.len() && chars[k].is_whitespace() {
        k += 1;
    }
    if k >= chars.len() || chars[k] != '{' {
        return None;
    }
    k += 1;
    let begin = k;
    while k < chars.len() && chars[k] != '}' {
        if chars[k] == '{' || chars[k] == '\\' {
            return None;
        }
        k += 1;
    }
    if k >= chars.len() || chars[k] != '}' {
        return None;
    }
    let name: String = chars[begin..k].iter().collect();
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some((trimmed.to_string(), k + 1))
    }
}
