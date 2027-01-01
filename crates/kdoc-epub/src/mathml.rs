//! Pure-Rust recursive-descent LaTeX to Presentation MathML converter
//! mirroring `transfer/epub/mathml.go`.

use crate::EpubError;
use crate::xhtml::xml_escape_text;

/// Converts a bounded LaTeX expression into EPUB 3 compatible MathML.
/// Complex or unknown macros return `EpubError::UnsupportedLaTeX` for safe fallback.
pub fn latex_to_mathml(latex: &str, display_mode: bool) -> Result<String, EpubError> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err(EpubError::UnsupportedLaTeX);
    }
    let tokens = tokenize_latex(trimmed)?;
    let mut p = LatexParser { tokens, pos: 0 };
    let nodes = p.parse_seq("")?;
    if p.pos < p.tokens.len() {
        return Err(EpubError::UnsupportedLaTeX);
    }
    let mut inner = String::new();
    for n in &nodes {
        n.write_mathml(&mut inner);
    }
    let display_attr = if display_mode { "block" } else { "inline" };
    Ok(format!(
        r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="{display_attr}"><mrow>{inner}</mrow></math>"#
    ))
}

fn greek_and_symbol(cmd: &str) -> Option<&'static str> {
    let sym = match cmd {
        // Lowercase Greek
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        // Uppercase Greek
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Operators & relations
        "times" => "×",
        "div" => "÷",
        "cdot" => "⋅",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "•",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "perp" => "⊥",
        "parallel" => "∥",
        // Set & logic
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        // Calculus & misc
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "aleph" => "ℵ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "wp" => "℘",
        "angle" => "∠",
        "degree" => "°",
        "prime" => "′",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        // Arrows
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        // Escaped literal delimiters & spacing
        "{" => "{",
        "}" => "}",
        "%" => "%",
        "&" => "&",
        "$" => "$",
        "#" => "#",
        "_" => "_",
        "," | ";" | " " => " ",
        "quad" => "  ",
        "qquad" => "    ",
        _ => return None,
    };
    Some(sym)
}

fn nary_operator(cmd: &str) -> Option<&'static str> {
    match cmd {
        "sum" => Some("∑"),
        "prod" => Some("∏"),
        "int" => Some("∫"),
        "iint" => Some("∬"),
        "oint" => Some("∮"),
        _ => None,
    }
}

fn is_named_function(cmd: &str) -> bool {
    matches!(
        cmd,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "log"
            | "ln"
            | "lg"
            | "exp"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "det"
            | "gcd"
            | "arg"
            | "deg"
    )
}

fn accent_char(cmd: &str) -> Option<&'static str> {
    match cmd {
        "hat" => Some("^"),
        "bar" => Some("¯"),
        "vec" => Some("→"),
        "tilde" => Some("~"),
        "dot" => Some("˙"),
        _ => None,
    }
}

fn text_style_macro(cmd: &str) -> Option<&'static str> {
    match cmd {
        "text" | "mathrm" | "textrm" => Some("normal"),
        "mathbf" | "textbf" => Some("bold"),
        "mathit" => Some("italic"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokKind {
    Text,
    Cmd,
    LBrace,
    RBrace,
    LBrack,
    RBrack,
    Sup,
    Sub,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokKind,
    val: String,
    space_before: bool,
}

fn tokenize_latex(s: &str) -> Result<Vec<Token>, EpubError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut had_space = false;
    while i < chars.len() {
        let r = chars[i];
        if r.is_whitespace() {
            had_space = true;
            i += 1;
            continue;
        }
        let sb = had_space;
        had_space = false;
        match r {
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err(EpubError::UnsupportedLaTeX);
                }
                let next = chars[i + 1];
                if next == '\\' {
                    return Err(EpubError::UnsupportedLaTeX);
                }
                if next.is_alphabetic() {
                    let mut j = i + 1;
                    while j < chars.len() && chars[j].is_alphabetic() {
                        j += 1;
                    }
                    let cmd: String = chars[i + 1..j].iter().collect();
                    if matches!(cmd.as_str(), "begin" | "end" | "newcommand" | "def") {
                        return Err(EpubError::UnsupportedLaTeX);
                    }
                    tokens.push(Token {
                        kind: TokKind::Cmd,
                        val: cmd,
                        space_before: sb,
                    });
                    i = j;
                } else {
                    tokens.push(Token {
                        kind: TokKind::Cmd,
                        val: next.to_string(),
                        space_before: sb,
                    });
                    i += 2;
                }
            }
            '{' => {
                tokens.push(Token {
                    kind: TokKind::LBrace,
                    val: "{".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            '}' => {
                tokens.push(Token {
                    kind: TokKind::RBrace,
                    val: "}".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            '[' => {
                tokens.push(Token {
                    kind: TokKind::LBrack,
                    val: "[".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            ']' => {
                tokens.push(Token {
                    kind: TokKind::RBrack,
                    val: "]".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            '^' => {
                tokens.push(Token {
                    kind: TokKind::Sup,
                    val: "^".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            '_' => {
                tokens.push(Token {
                    kind: TokKind::Sub,
                    val: "_".to_string(),
                    space_before: sb,
                });
                i += 1;
            }
            '&' => return Err(EpubError::UnsupportedLaTeX),
            _ => {
                tokens.push(Token {
                    kind: TokKind::Text,
                    val: r.to_string(),
                    space_before: sb,
                });
                i += 1;
            }
        }
    }
    Ok(tokens)
}

enum MathNode {
    Leaf {
        tag: &'static str,
        text: String,
        variant: Option<&'static str>,
    },
    Row(Vec<MathNode>),
    Frac {
        num: Box<MathNode>,
        den: Box<MathNode>,
    },
    Sqrt {
        deg: Option<Box<MathNode>>,
        base: Box<MathNode>,
    },
    Script {
        base: Box<MathNode>,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
    },
    Nary {
        chr: &'static str,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
    },
    Accent {
        chr: &'static str,
        base: Box<MathNode>,
    },
    Fenced {
        left: String,
        right: String,
        body: Box<MathNode>,
    },
}

impl MathNode {
    fn write_mathml(&self, out: &mut String) {
        match self {
            Self::Leaf { tag, text, variant } => {
                if text.is_empty() {
                    return;
                }
                let esc = xml_escape_text(text);
                if let Some(v) = variant {
                    out.push('<');
                    out.push_str(tag);
                    out.push_str(r#" mathvariant=""#);
                    out.push_str(v);
                    out.push_str(r#"">"#);
                    out.push_str(&esc);
                    out.push_str("</");
                    out.push_str(tag);
                    out.push('>');
                } else {
                    out.push('<');
                    out.push_str(tag);
                    out.push('>');
                    out.push_str(&esc);
                    out.push_str("</");
                    out.push_str(tag);
                    out.push('>');
                }
            }
            Self::Row(children) => {
                out.push_str("<mrow>");
                for c in children {
                    c.write_mathml(out);
                }
                out.push_str("</mrow>");
            }
            Self::Frac { num, den } => {
                out.push_str("<mfrac><mrow>");
                num.write_mathml(out);
                out.push_str("</mrow><mrow>");
                den.write_mathml(out);
                out.push_str("</mrow></mfrac>");
            }
            Self::Sqrt { deg, base } => match deg {
                None => {
                    out.push_str("<msqrt><mrow>");
                    base.write_mathml(out);
                    out.push_str("</mrow></msqrt>");
                }
                Some(d) => {
                    out.push_str("<mroot><mrow>");
                    base.write_mathml(out);
                    out.push_str("</mrow><mrow>");
                    d.write_mathml(out);
                    out.push_str("</mrow></mroot>");
                }
            },
            Self::Script { base, sub, sup } => match (sub, sup) {
                (Some(sb), Some(sp)) => {
                    out.push_str("<msubsup><mrow>");
                    base.write_mathml(out);
                    out.push_str("</mrow><mrow>");
                    sb.write_mathml(out);
                    out.push_str("</mrow><mrow>");
                    sp.write_mathml(out);
                    out.push_str("</mrow></msubsup>");
                }
                (Some(sb), None) => {
                    out.push_str("<msub><mrow>");
                    base.write_mathml(out);
                    out.push_str("</mrow><mrow>");
                    sb.write_mathml(out);
                    out.push_str("</mrow></msub>");
                }
                (None, Some(sp)) => {
                    out.push_str("<msup><mrow>");
                    base.write_mathml(out);
                    out.push_str("</mrow><mrow>");
                    sp.write_mathml(out);
                    out.push_str("</mrow></msup>");
                }
                (None, None) => base.write_mathml(out),
            },
            Self::Nary { chr, sub, sup } => {
                let op = format!("<mo>{}</mo>", xml_escape_text(chr));
                match (sub, sup) {
                    (Some(sb), Some(sp)) => {
                        out.push_str("<munderover>");
                        out.push_str(&op);
                        out.push_str("<mrow>");
                        sb.write_mathml(out);
                        out.push_str("</mrow><mrow>");
                        sp.write_mathml(out);
                        out.push_str("</mrow></munderover>");
                    }
                    (Some(sb), None) => {
                        out.push_str("<munder>");
                        out.push_str(&op);
                        out.push_str("<mrow>");
                        sb.write_mathml(out);
                        out.push_str("</mrow></munder>");
                    }
                    (None, Some(sp)) => {
                        out.push_str("<mover>");
                        out.push_str(&op);
                        out.push_str("<mrow>");
                        sp.write_mathml(out);
                        out.push_str("</mrow></mover>");
                    }
                    (None, None) => out.push_str(&op),
                }
            }
            Self::Accent { chr, base } => {
                out.push_str(r#"<mover accent="true"><mrow>"#);
                base.write_mathml(out);
                out.push_str("</mrow><mo>");
                out.push_str(&xml_escape_text(chr));
                out.push_str("</mo></mover>");
            }
            Self::Fenced { left, right, body } => {
                out.push_str("<mrow>");
                if !left.is_empty() {
                    out.push_str("<mo>");
                    out.push_str(&xml_escape_text(left));
                    out.push_str("</mo>");
                }
                body.write_mathml(out);
                if !right.is_empty() {
                    out.push_str("<mo>");
                    out.push_str(&xml_escape_text(right));
                    out.push_str("</mo>");
                }
                out.push_str("</mrow>");
            }
        }
    }
}

struct LatexParser {
    tokens: Vec<Token>,
    pos: usize,
}

impl LatexParser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos >= self.tokens.len() {
            None
        } else {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        }
    }

    fn parse_seq(&mut self, stop_cmd: &str) -> Result<Vec<MathNode>, EpubError> {
        let mut nodes = Vec::new();
        loop {
            let Some(tok) = self.peek() else {
                if !stop_cmd.is_empty() {
                    return Err(EpubError::UnsupportedLaTeX);
                }
                break;
            };
            if tok.kind == TokKind::RBrace {
                if stop_cmd == "}" {
                    self.next();
                }
                break;
            }
            if !stop_cmd.is_empty() && tok.kind == TokKind::Cmd && tok.val == stop_cmd {
                self.next();
                break;
            }
            if matches!(tok.kind, TokKind::Sup | TokKind::Sub) {
                return Err(EpubError::UnsupportedLaTeX);
            }
            nodes.push(self.parse_atom_with_scripts()?);
        }
        Ok(nodes)
    }

    fn parse_atom_with_scripts(&mut self) -> Result<MathNode, EpubError> {
        let base = self.parse_atom()?;
        let mut sub: Option<MathNode> = None;
        let mut sup: Option<MathNode> = None;
        while let Some(tok) = self.peek() {
            if tok.kind == TokKind::Sub {
                if sub.is_some() {
                    return Err(EpubError::UnsupportedLaTeX);
                }
                self.next();
                sub = Some(self.parse_group_or_atom()?);
            } else if tok.kind == TokKind::Sup {
                if sup.is_some() {
                    return Err(EpubError::UnsupportedLaTeX);
                }
                self.next();
                sup = Some(self.parse_group_or_atom()?);
            } else {
                break;
            }
        }
        if sub.is_some() || sup.is_some() {
            if let MathNode::Nary {
                chr,
                sub: None,
                sup: None,
            } = base
            {
                return Ok(MathNode::Nary {
                    chr,
                    sub: sub.map(Box::new),
                    sup: sup.map(Box::new),
                });
            }
            return Ok(MathNode::Script {
                base: Box::new(base),
                sub: sub.map(Box::new),
                sup: sup.map(Box::new),
            });
        }
        Ok(base)
    }

    fn parse_group_or_atom(&mut self) -> Result<MathNode, EpubError> {
        let Some(tok) = self.peek() else {
            return Err(EpubError::UnsupportedLaTeX);
        };
        if tok.kind == TokKind::LBrace {
            self.next();
            let seq = self.parse_seq("}")?;
            return Ok(MathNode::Row(seq));
        }
        self.parse_atom()
    }

    fn parse_bracket_group(&mut self) -> Result<Option<MathNode>, EpubError> {
        let Some(tok) = self.peek() else {
            return Ok(None);
        };
        if tok.kind != TokKind::LBrack {
            return Ok(None);
        }
        self.next();
        let mut nodes = Vec::new();
        loop {
            let Some(t) = self.peek() else {
                return Err(EpubError::UnsupportedLaTeX);
            };
            if t.kind == TokKind::RBrack {
                self.next();
                return Ok(Some(MathNode::Row(nodes)));
            }
            nodes.push(self.parse_atom_with_scripts()?);
        }
    }

    fn parse_atom(&mut self) -> Result<MathNode, EpubError> {
        let tok = self.next().ok_or(EpubError::UnsupportedLaTeX)?;
        match tok.kind {
            TokKind::LBrace => {
                let seq = self.parse_seq("}")?;
                Ok(MathNode::Row(seq))
            }
            TokKind::LBrack => Ok(MathNode::Leaf {
                tag: "mo",
                text: "[".to_string(),
                variant: None,
            }),
            TokKind::RBrack => Ok(MathNode::Leaf {
                tag: "mo",
                text: "]".to_string(),
                variant: None,
            }),
            TokKind::Text => {
                let first = tok.val.chars().next().ok_or(EpubError::UnsupportedLaTeX)?;
                if first.is_ascii_digit() {
                    let mut buf = tok.val;
                    while let Some(nxt) = self.peek() {
                        if nxt.kind != TokKind::Text || nxt.space_before {
                            break;
                        }
                        let Some(r) = nxt.val.chars().next() else {
                            break;
                        };
                        if !r.is_ascii_digit() && r != '.' {
                            break;
                        }
                        let next_tok = self.next().expect("checked peek");
                        buf.push_str(&next_tok.val);
                    }
                    return Ok(MathNode::Leaf {
                        tag: "mn",
                        text: buf,
                        variant: None,
                    });
                }
                if first.is_alphabetic() {
                    return Ok(MathNode::Leaf {
                        tag: "mi",
                        text: tok.val,
                        variant: None,
                    });
                }
                Ok(MathNode::Leaf {
                    tag: "mo",
                    text: tok.val,
                    variant: None,
                })
            }
            TokKind::Cmd => self.parse_command(&tok.val),
            _ => Err(EpubError::UnsupportedLaTeX),
        }
    }

    fn parse_command(&mut self, cmd: &str) -> Result<MathNode, EpubError> {
        match cmd {
            "frac" | "dfrac" | "tfrac" => {
                let num = self.parse_group_or_atom()?;
                let den = self.parse_group_or_atom()?;
                return Ok(MathNode::Frac {
                    num: Box::new(num),
                    den: Box::new(den),
                });
            }
            "sqrt" => {
                let deg = self.parse_bracket_group()?;
                let base = self.parse_group_or_atom()?;
                return Ok(MathNode::Sqrt {
                    deg: deg.map(Box::new),
                    base: Box::new(base),
                });
            }
            "left" => {
                let left = self.parse_delimiter()?;
                let body = self.parse_seq("right")?;
                let right = self.parse_delimiter()?;
                return Ok(MathNode::Fenced {
                    left,
                    right,
                    body: Box::new(MathNode::Row(body)),
                });
            }
            "right" => return Err(EpubError::UnsupportedLaTeX),
            _ => {}
        }

        if let Some(chr) = nary_operator(cmd) {
            return Ok(MathNode::Nary {
                chr,
                sub: None,
                sup: None,
            });
        }
        if let Some(chr) = accent_char(cmd) {
            let base = self.parse_group_or_atom()?;
            return Ok(MathNode::Accent {
                chr,
                base: Box::new(base),
            });
        }
        if let Some(style) = text_style_macro(cmd) {
            let inner = self.parse_group_raw_text()?;
            if matches!(cmd, "text" | "textrm") {
                return Ok(MathNode::Leaf {
                    tag: "mtext",
                    text: inner,
                    variant: None,
                });
            }
            return Ok(MathNode::Leaf {
                tag: "mi",
                text: inner,
                variant: Some(style),
            });
        }
        if is_named_function(cmd) {
            return Ok(MathNode::Leaf {
                tag: "mi",
                text: cmd.to_string(),
                variant: Some("normal"),
            });
        }
        if let Some(sym) = greek_and_symbol(cmd) {
            let tag = if sym.chars().next().is_some_and(char::is_alphabetic) {
                "mi"
            } else {
                "mo"
            };
            return Ok(MathNode::Leaf {
                tag,
                text: sym.to_string(),
                variant: None,
            });
        }
        Err(EpubError::UnsupportedLaTeX)
    }

    fn parse_delimiter(&mut self) -> Result<String, EpubError> {
        let tok = self.next().ok_or(EpubError::UnsupportedLaTeX)?;
        match tok.kind {
            TokKind::Text => {
                if tok.val == "." {
                    Ok(String::new())
                } else {
                    Ok(tok.val)
                }
            }
            TokKind::LBrack => Ok("[".to_string()),
            TokKind::RBrack => Ok("]".to_string()),
            TokKind::Cmd => match tok.val.as_str() {
                "{" => Ok("{".to_string()),
                "}" => Ok("}".to_string()),
                "|" | "Vert" => Ok("‖".to_string()),
                "langle" => Ok("⟨".to_string()),
                "rangle" => Ok("⟩".to_string()),
                "lfloor" => Ok("⌊".to_string()),
                "rfloor" => Ok("⌋".to_string()),
                "lceil" => Ok("⌈".to_string()),
                "rceil" => Ok("⌉".to_string()),
                other => greek_and_symbol(other)
                    .map(str::to_string)
                    .ok_or(EpubError::UnsupportedLaTeX),
            },
            _ => Err(EpubError::UnsupportedLaTeX),
        }
    }

    fn parse_group_raw_text(&mut self) -> Result<String, EpubError> {
        let Some(tok) = self.peek() else {
            return Err(EpubError::UnsupportedLaTeX);
        };
        if tok.kind != TokKind::LBrace {
            let t = self.next().expect("checked peek");
            return Ok(t.val);
        }
        self.next();
        let mut out = String::new();
        let mut depth = 1usize;
        while depth > 0 {
            let t = self.next().ok_or(EpubError::UnsupportedLaTeX)?;
            match t.kind {
                TokKind::LBrace => {
                    depth += 1;
                    out.push('{');
                }
                TokKind::RBrace => {
                    depth -= 1;
                    if depth > 0 {
                        out.push('}');
                    }
                }
                TokKind::Cmd => {
                    if let Some(sym) = greek_and_symbol(&t.val) {
                        out.push_str(sym);
                    } else {
                        return Err(EpubError::UnsupportedLaTeX);
                    }
                }
                _ => {
                    if t.space_before && !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&t.val);
                }
            }
        }
        Ok(out)
    }
}
