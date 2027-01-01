//! Bidirectional LaTeX <-> Office MathML (OMML) converter mirroring
//! `transfer/docx/omml.go` and `transfer/docx/parse.go:extractOMML`.

use crate::DocxError;
use crate::xml_dom::{XmlNode, xml_escape_attr, xml_escape_text};

fn greek_or_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ϵ",
        "varepsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ", "vartheta" => "ϑ",
        "iota" => "ι", "kappa" => "κ", "lambda" => "λ", "mu" => "μ", "nu" => "ν",
        "xi" => "ξ", "pi" => "π", "varpi" => "ϖ", "rho" => "ρ", "varrho" => "ϱ",
        "sigma" => "σ", "varsigma" => "ς", "tau" => "τ", "upsilon" => "υ", "phi" => "ϕ",
        "varphi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ", "Xi" => "Ξ",
        "Pi" => "Π", "Sigma" => "Σ", "Upsilon" => "Υ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω",
        "times" => "×", "div" => "÷", "cdot" => "⋅", "pm" => "±", "mp" => "∓",
        "ast" => "∗", "star" => "⋆", "circ" => "∘", "bullet" => "•",
        "leq" | "le" => "≤", "geq" | "ge" => "≥", "neq" | "ne" => "≠",
        "approx" => "≈", "equiv" => "≡", "sim" => "∼", "simeq" => "≃", "cong" => "≅",
        "propto" => "∝", "ll" => "≪", "gg" => "≫", "perp" => "⊥", "parallel" => "∥",
        "in" => "∈", "notin" => "∉", "ni" => "∋",
        "subset" => "⊂", "subseteq" => "⊆", "supset" => "⊃", "supseteq" => "⊇",
        "cup" => "∪", "cap" => "∩", "emptyset" | "varnothing" => "∅",
        "forall" => "∀", "exists" => "∃", "nexists" => "∄", "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧", "lor" | "vee" => "∨",
        "infty" => "∞", "partial" => "∂", "nabla" => "∇", "hbar" => "ℏ", "ell" => "ℓ",
        "aleph" => "ℵ", "Re" => "ℜ", "Im" => "ℑ", "wp" => "℘", "angle" => "∠", "degree" => "°",
        "prime" => "′", "dots" | "ldots" => "…", "cdots" => "⋯", "vdots" => "⋮", "ddots" => "⋱",
        "to" | "rightarrow" => "→", "leftarrow" => "←", "leftrightarrow" => "↔",
        "Rightarrow" => "⇒", "Leftarrow" => "⇐", "Leftrightarrow" => "⇔",
        "mapsto" => "↦", "uparrow" => "↑", "downarrow" => "↓",
        "{" => "{", "}" => "}", "%" => "%", "&" => "&", "$" => "$", "#" => "#", "_" => "_",
        "," | ";" | " " => " ", "quad" => "  ", "qquad" => "    ",
        _ => return None,
    })
}

fn nary_operator(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "oint" => "∮",
        _ => return None,
    })
}

fn is_named_function(cmd: &str) -> bool {
    matches!(
        cmd,
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc"
            | "arcsin" | "arccos" | "arctan"
            | "sinh" | "cosh" | "tanh"
            | "log" | "ln" | "lg" | "exp"
            | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "arg" | "deg"
    )
}

fn accent_char(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "hat" => "\u{0302}",
        "bar" => "\u{0304}",
        "vec" => "\u{20d7}",
        "tilde" => "\u{0303}",
        "dot" => "\u{0307}",
        _ => return None,
    })
}

fn text_style_macro(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "text" | "mathrm" | "textrm" => "p",
        "mathbf" | "textbf" => "b",
        "mathit" => "i",
        _ => return None,
    })
}

/// Converts a bounded LaTeX math expression into OMML (`<m:oMath>` or `<m:oMathPara>`).
pub fn latex_to_omml(latex: &str, display_mode: bool) -> Result<String, DocxError> {
    latex_to_omml_aligned(latex, display_mode, "")
}

/// Converts a bounded LaTeX math expression into OMML with optional display alignment.
pub fn latex_to_omml_aligned(
    latex: &str,
    display_mode: bool,
    align: &str,
) -> Result<String, DocxError> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err(DocxError::UnsupportedLaTeX);
    }
    let tokens = tokenize_latex(trimmed)?;
    let mut parser = LatexParser { tokens, pos: 0 };
    let nodes = parser.parse_seq("")?;
    if parser.pos < parser.tokens.len() {
        return Err(DocxError::UnsupportedLaTeX);
    }
    let mut inner = String::new();
    for n in &nodes {
        n.write_omml(&mut inner);
    }
    let omath = format!("<m:oMath>{inner}</m:oMath>");
    if display_mode {
        match align {
            "left" | "right" => Ok(format!(
                r#"<m:oMathPara><m:oMathParaPr><m:jc m:val="{align}"/></m:oMathParaPr>{omath}</m:oMathPara>"#
            )),
            _ => Ok(format!("<m:oMathPara>{omath}</m:oMathPara>")),
        }
    } else {
        Ok(omath)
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

fn tokenize_latex(s: &str) -> Result<Vec<Token>, DocxError> {
    let chars: Vec<char> = s.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut had_space = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            had_space = true;
            i += 1;
            continue;
        }
        let sb = had_space;
        had_space = false;
        match ch {
            '\\' => {
                if i + 1 >= chars.len() {
                    return Err(DocxError::UnsupportedLaTeX);
                }
                let next = chars[i + 1];
                if next == '\\' {
                    return Err(DocxError::UnsupportedLaTeX);
                }
                if next.is_alphabetic() {
                    let mut j = i + 1;
                    while j < chars.len() && chars[j].is_alphabetic() {
                        j += 1;
                    }
                    let cmd: String = chars[i + 1..j].iter().collect();
                    if matches!(cmd.as_str(), "begin" | "end" | "newcommand" | "def") {
                        return Err(DocxError::UnsupportedLaTeX);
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
                tokens.push(Token { kind: TokKind::LBrace, val: "{".to_string(), space_before: sb });
                i += 1;
            }
            '}' => {
                tokens.push(Token { kind: TokKind::RBrace, val: "}".to_string(), space_before: sb });
                i += 1;
            }
            '[' => {
                tokens.push(Token { kind: TokKind::LBrack, val: "[".to_string(), space_before: sb });
                i += 1;
            }
            ']' => {
                tokens.push(Token { kind: TokKind::RBrack, val: "]".to_string(), space_before: sb });
                i += 1;
            }
            '^' => {
                tokens.push(Token { kind: TokKind::Sup, val: "^".to_string(), space_before: sb });
                i += 1;
            }
            '_' => {
                tokens.push(Token { kind: TokKind::Sub, val: "_".to_string(), space_before: sb });
                i += 1;
            }
            '&' => return Err(DocxError::UnsupportedLaTeX),
            _ => {
                tokens.push(Token { kind: TokKind::Text, val: ch.to_string(), space_before: sb });
                i += 1;
            }
        }
    }
    Ok(tokens)
}

type ScriptPair = (Option<Box<OmmlNode>>, Option<Box<OmmlNode>>);

enum OmmlNode {
    Seq(Vec<OmmlNode>),
    Run { text: String, normal: bool, style: &'static str },
    Frac { num: Box<OmmlNode>, den: Box<OmmlNode> },
    Rad { deg: Option<Box<OmmlNode>>, base: Box<OmmlNode> },
    Script { base: Box<OmmlNode>, sub: Option<Box<OmmlNode>>, sup: Option<Box<OmmlNode>> },
    Nary { chr: &'static str, sub: Option<Box<OmmlNode>>, sup: Option<Box<OmmlNode>> },
    LimLow { base: Box<OmmlNode>, lim: Box<OmmlNode> },
    Delim { beg: &'static str, end: &'static str, body: Box<OmmlNode> },
    Accent { chr: &'static str, base: Box<OmmlNode> },
}

impl OmmlNode {
    fn write_omml(&self, out: &mut String) {
        match self {
            Self::Seq(items) => {
                for n in items {
                    n.write_omml(out);
                }
            }
            Self::Run { text, normal, style } => {
                if text.is_empty() {
                    return;
                }
                out.push_str("<m:r>");
                if *normal || !style.is_empty() {
                    out.push_str("<m:rPr>");
                    if *normal {
                        out.push_str("<m:nor/>");
                    }
                    if !style.is_empty() {
                        out.push_str(&format!(r#"<m:sty m:val="{style}"/>"#));
                    }
                    out.push_str("</m:rPr>");
                }
                out.push_str(&format!(
                    r#"<m:t xml:space="preserve">{}</m:t></m:r>"#,
                    xml_escape_text(text)
                ));
            }
            Self::Frac { num, den } => {
                out.push_str("<m:f><m:num>");
                num.write_omml(out);
                out.push_str("</m:num><m:den>");
                den.write_omml(out);
                out.push_str("</m:den></m:f>");
            }
            Self::Rad { deg, base } => {
                out.push_str("<m:rad>");
                if let Some(d) = deg {
                    out.push_str("<m:deg>");
                    d.write_omml(out);
                    out.push_str("</m:deg>");
                } else {
                    out.push_str(r#"<m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/>"#);
                }
                out.push_str("<m:e>");
                base.write_omml(out);
                out.push_str("</m:e></m:rad>");
            }
            Self::Script { base, sub, sup } => match (sub, sup) {
                (Some(sb), Some(sp)) => {
                    out.push_str("<m:sSubSup><m:e>");
                    base.write_omml(out);
                    out.push_str("</m:e><m:sub>");
                    sb.write_omml(out);
                    out.push_str("</m:sub><m:sup>");
                    sp.write_omml(out);
                    out.push_str("</m:sup></m:sSubSup>");
                }
                (Some(sb), None) => {
                    out.push_str("<m:sSub><m:e>");
                    base.write_omml(out);
                    out.push_str("</m:e><m:sub>");
                    sb.write_omml(out);
                    out.push_str("</m:sub></m:sSub>");
                }
                (None, Some(sp)) => {
                    out.push_str("<m:sSup><m:e>");
                    base.write_omml(out);
                    out.push_str("</m:e><m:sup>");
                    sp.write_omml(out);
                    out.push_str("</m:sup></m:sSup>");
                }
                (None, None) => base.write_omml(out),
            },
            Self::Nary { chr, sub, sup } => {
                out.push_str(&format!(
                    r#"<m:nary><m:naryPr><m:chr m:val="{}"/><m:limLoc m:val="subSup"/>"#,
                    xml_escape_attr(chr)
                ));
                if sub.is_none() {
                    out.push_str(r#"<m:subHide m:val="1"/>"#);
                }
                if sup.is_none() {
                    out.push_str(r#"<m:supHide m:val="1"/>"#);
                }
                out.push_str("</m:naryPr>");
                if let Some(sb) = sub {
                    out.push_str("<m:sub>");
                    sb.write_omml(out);
                    out.push_str("</m:sub>");
                } else {
                    out.push_str("<m:sub/>");
                }
                if let Some(sp) = sup {
                    out.push_str("<m:sup>");
                    sp.write_omml(out);
                    out.push_str("</m:sup>");
                } else {
                    out.push_str("<m:sup/>");
                }
                out.push_str("<m:e/></m:nary>");
            }
            Self::LimLow { base, lim } => {
                out.push_str("<m:limLow><m:e>");
                base.write_omml(out);
                out.push_str("</m:e><m:lim>");
                lim.write_omml(out);
                out.push_str("</m:lim></m:limLow>");
            }
            Self::Delim { beg, end, body } => {
                out.push_str(&format!(
                    r#"<m:d><m:dPr><m:begChr m:val="{}"/><m:endChr m:val="{}"/></m:dPr><m:e>"#,
                    xml_escape_attr(beg),
                    xml_escape_attr(end)
                ));
                body.write_omml(out);
                out.push_str("</m:e></m:d>");
            }
            Self::Accent { chr, base } => {
                out.push_str(&format!(
                    r#"<m:acc><m:accPr><m:chr m:val="{}"/></m:accPr><m:e>"#,
                    xml_escape_attr(chr)
                ));
                base.write_omml(out);
                out.push_str("</m:e></m:acc>");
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
            return None;
        }
        let tok = self.tokens[self.pos].clone();
        self.pos += 1;
        Some(tok)
    }

    fn parse_seq(&mut self, stop_at: &str) -> Result<Vec<OmmlNode>, DocxError> {
        let mut seq = Vec::new();
        loop {
            let Some(tok) = self.peek() else {
                return if stop_at.is_empty() {
                    Ok(seq)
                } else {
                    Err(DocxError::UnsupportedLaTeX)
                };
            };
            if stop_at == "}" && tok.kind == TokKind::RBrace {
                self.next();
                return Ok(seq);
            }
            if stop_at == "]" && tok.kind == TokKind::RBrack {
                self.next();
                return Ok(seq);
            }
            if stop_at == "right" && tok.kind == TokKind::Cmd && tok.val == "right" {
                return Ok(seq);
            }
            if tok.kind == TokKind::RBrace {
                return Err(DocxError::UnsupportedLaTeX);
            }
            seq.push(self.parse_item()?);
        }
    }

    fn parse_item(&mut self) -> Result<OmmlNode, DocxError> {
        let Some(tok) = self.peek().cloned() else {
            return Err(DocxError::UnsupportedLaTeX);
        };
        if tok.kind == TokKind::Cmd {
            if let Some(chr) = nary_operator(&tok.val) {
                self.next();
                let (sub, sup) = self.parse_optional_scripts()?;
                return Ok(OmmlNode::Nary { chr, sub, sup });
            }
            if tok.val == "lim" {
                self.next();
                let (sub, sup) = self.parse_optional_scripts()?;
                let mut base = OmmlNode::Run {
                    text: "lim".to_string(),
                    normal: true,
                    style: "p",
                };
                if let Some(sp) = sup {
                    base = OmmlNode::Script {
                        base: Box::new(base),
                        sub: None,
                        sup: Some(sp),
                    };
                }
                return Ok(match sub {
                    Some(sb) => OmmlNode::LimLow {
                        base: Box::new(base),
                        lim: sb,
                    },
                    None => base,
                });
            }
        }
        let atom = self.parse_atom()?;
        let (sub, sup) = self.parse_optional_scripts()?;
        if sub.is_some() || sup.is_some() {
            Ok(OmmlNode::Script {
                base: Box::new(atom),
                sub,
                sup,
            })
        } else {
            Ok(atom)
        }
    }

    fn parse_optional_scripts(&mut self) -> Result<ScriptPair, DocxError> {
        let mut sub = None;
        let mut sup = None;
        while let Some(tok) = self.peek() {
            if tok.kind == TokKind::Sub && sub.is_none() {
                self.next();
                sub = Some(Box::new(self.parse_atom()?));
            } else if tok.kind == TokKind::Sup && sup.is_none() {
                self.next();
                sup = Some(Box::new(self.parse_atom()?));
            } else {
                break;
            }
        }
        Ok((sub, sup))
    }

    fn parse_atom(&mut self) -> Result<OmmlNode, DocxError> {
        let tok = self.next().ok_or(DocxError::UnsupportedLaTeX)?;
        match tok.kind {
            TokKind::LBrace => Ok(OmmlNode::Seq(self.parse_seq("}")?)),
            TokKind::LBrack => Ok(OmmlNode::Run { text: "[".to_string(), normal: false, style: "" }),
            TokKind::RBrack => Ok(OmmlNode::Run { text: "]".to_string(), normal: false, style: "" }),
            TokKind::Text => Ok(OmmlNode::Run { text: tok.val, normal: false, style: "" }),
            TokKind::Cmd => self.parse_command(&tok.val),
            _ => Err(DocxError::UnsupportedLaTeX),
        }
    }

    fn parse_command(&mut self, cmd: &str) -> Result<OmmlNode, DocxError> {
        match cmd {
            "frac" | "dfrac" | "tfrac" => {
                let num = Box::new(self.parse_atom()?);
                let den = Box::new(self.parse_atom()?);
                return Ok(OmmlNode::Frac { num, den });
            }
            "sqrt" => {
                let deg = if self.peek().is_some_and(|t| t.kind == TokKind::LBrack) {
                    self.next();
                    Some(Box::new(OmmlNode::Seq(self.parse_seq("]")?)))
                } else {
                    None
                };
                let base = Box::new(self.parse_atom()?);
                return Ok(OmmlNode::Rad { deg, base });
            }
            "left" => {
                let beg = self.parse_delimiter()?;
                let body = Box::new(OmmlNode::Seq(self.parse_seq("right")?));
                let rt = self.next().ok_or(DocxError::UnsupportedLaTeX)?;
                if rt.kind != TokKind::Cmd || rt.val != "right" {
                    return Err(DocxError::UnsupportedLaTeX);
                }
                let end = self.parse_delimiter()?;
                return Ok(OmmlNode::Delim { beg, end, body });
            }
            "right" => return Err(DocxError::UnsupportedLaTeX),
            _ => {}
        }
        if let Some(style) = text_style_macro(cmd) {
            let text = self.parse_raw_brace_text()?;
            return Ok(OmmlNode::Run { text, normal: true, style });
        }
        if let Some(chr) = accent_char(cmd) {
            let base = Box::new(self.parse_atom()?);
            return Ok(OmmlNode::Accent { chr, base });
        }
        if is_named_function(cmd) {
            return Ok(OmmlNode::Run { text: cmd.to_string(), normal: true, style: "p" });
        }
        if let Some(sym) = greek_or_symbol(cmd) {
            return Ok(OmmlNode::Run { text: sym.to_string(), normal: false, style: "" });
        }
        Err(DocxError::UnsupportedLaTeX)
    }

    fn parse_delimiter(&mut self) -> Result<&'static str, DocxError> {
        let tok = self.next().ok_or(DocxError::UnsupportedLaTeX)?;
        match tok.kind {
            TokKind::Text => match tok.val.as_str() {
                "." => Ok(""),
                "(" => Ok("("),
                ")" => Ok(")"),
                "|" => Ok("|"),
                _ => Err(DocxError::UnsupportedLaTeX),
            },
            TokKind::LBrack => Ok("["),
            TokKind::RBrack => Ok("]"),
            TokKind::Cmd => match tok.val.as_str() {
                "{" => Ok("{"),
                "}" => Ok("}"),
                "langle" => Ok("⟨"),
                "rangle" => Ok("⟩"),
                "lvert" | "rvert" => Ok("|"),
                "lVert" | "rVert" => Ok("‖"),
                _ => Err(DocxError::UnsupportedLaTeX),
            },
            _ => Err(DocxError::UnsupportedLaTeX),
        }
    }

    fn parse_raw_brace_text(&mut self) -> Result<String, DocxError> {
        let tok = self.next().ok_or(DocxError::UnsupportedLaTeX)?;
        if tok.kind != TokKind::LBrace {
            return Err(DocxError::UnsupportedLaTeX);
        }
        let mut out = String::new();
        let mut depth = 1usize;
        while depth > 0 {
            let t = self.next().ok_or(DocxError::UnsupportedLaTeX)?;
            if t.kind == TokKind::LBrace {
                depth += 1;
                if depth > 1 {
                    out.push('{');
                }
                continue;
            }
            if t.kind == TokKind::RBrace {
                depth -= 1;
                if depth > 0 {
                    out.push('}');
                }
                continue;
            }
            if t.space_before && !out.is_empty() {
                out.push(' ');
            }
            match t.kind {
                TokKind::Cmd => {
                    if let Some(sym) = greek_or_symbol(&t.val) {
                        out.push_str(sym);
                    } else {
                        return Err(DocxError::UnsupportedLaTeX);
                    }
                }
                _ => out.push_str(&t.val),
            }
        }
        Ok(out)
    }
}

/// Extracts a LaTeX-like representation from an `<m:oMath>` or `<m:oMathPara>` node.
/// Returns `(latex, degraded)` where `degraded == true` flags matrix/eqArr/box/func flattening.
pub fn extract_omml(omath: &XmlNode) -> (String, bool) {
    let mut degraded = false;
    let res = omml_node_to_latex(omath, &mut degraded).trim().to_string();
    (res, degraded)
}

pub fn omml_node_to_latex(n: &XmlNode, degraded: &mut bool) -> String {
    match n.local.as_str() {
        "oMath" | "oMathPara" | "e" | "num" | "den" | "sub" | "sup" | "deg" | "lim" => {
            n.children.iter().map(|c| omml_node_to_latex(c, degraded)).collect()
        }
        "r" => n.children("t").map(|t| t.text.as_str()).collect(),
        "f" => {
            let num = n.child("num").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let den = n.child("den").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!(r"\frac{{{num}}}{{{den}}}")
        }
        "rad" => {
            let base = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let deg = n.child("deg").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let deg = deg.trim();
            if !deg.is_empty() {
                format!(r"\sqrt[{deg}]{{{base}}}")
            } else {
                format!(r"\sqrt{{{base}}}")
            }
        }
        "sSup" => {
            let base = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let sup = n.child("sup").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!("{base}^{{{sup}}}")
        }
        "sSub" => {
            let base = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let sub = n.child("sub").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!("{base}_{{{sub}}}")
        }
        "sSubSup" => {
            let base = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let sub = n.child("sub").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let sup = n.child("sup").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!("{base}_{{{sub}}}^{{{sup}}}")
        }
        "nary" => {
            let chr = n
                .child("naryPr")
                .and_then(|pr| pr.child("chr"))
                .map(|c| c.attr("val"))
                .filter(|s| !s.is_empty())
                .unwrap_or("∑");
            let op = match chr {
                "∑" => r"\sum",
                "∏" => r"\prod",
                "∫" => r"\int",
                "∬" => r"\iint",
                "∮" => r"\oint",
                other => other,
            };
            let sub = n.child("sub").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let sup = n.child("sup").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let body = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let mut out = op.to_string();
            if !sub.trim().is_empty() {
                out.push_str(&format!("_{{{}}}", sub.trim()));
            }
            if !sup.trim().is_empty() {
                out.push_str(&format!("^{{{}}}", sup.trim()));
            }
            if !body.is_empty() {
                out.push(' ');
                out.push_str(&body);
            }
            out
        }
        "d" => {
            let pr = n.child("dPr");
            let mut beg = pr
                .and_then(|p| p.child("begChr"))
                .map(|b| b.attr("val"))
                .unwrap_or("(");
            let mut end = pr
                .and_then(|p| p.child("endChr"))
                .map(|e| e.attr("val"))
                .unwrap_or(")");
            if beg.is_empty() {
                beg = ".";
            }
            if end.is_empty() {
                end = ".";
            }
            let body = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!(r"\left{beg} {body} \right{end}")
        }
        "limLow" => {
            let base = n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            let lim = n.child("lim").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default();
            format!("{base}_{{{lim}}}")
        }
        "acc" => n.child("e").map(|c| omml_node_to_latex(c, degraded)).unwrap_or_default(),
        "m" | "eqArr" | "box" | "func" => {
            *degraded = true;
            let parts: Vec<String> = n
                .children
                .iter()
                .map(|c| omml_node_to_latex(c, degraded))
                .filter(|p| !p.is_empty())
                .collect();
            parts.join(" ")
        }
        other if other.ends_with("Pr") => String::new(),
        _ => n.children.iter().map(|c| omml_node_to_latex(c, degraded)).collect(),
    }
}
