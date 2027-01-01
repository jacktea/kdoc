// Pure-Typst math helper prelude for native Rust `mitex::convert_math` output.
// Eliminates the `@preview/mitex:0.2.7` package cache dependency completely.
//
// IMPORTANT: Never shadow Typst built-in markup/layout functions (such as `text`,
// `color`, `space`, `int`, `sub`, `super`, `raw`, `image`, `table`, etc.) because
// `docs/*.typ` imports this file with `#import "/mitex-prelude.typ": *`.

#let matrix(..args) = math.mat(delim: none, ..args)
#let pmatrix(..args) = math.mat(delim: "(", ..args)
#let bmatrix(..args) = math.mat(delim: "[", ..args)
#let Bmatrix(..args) = math.mat(delim: "{", ..args)
#let vmatrix(..args) = math.mat(delim: "|", ..args)
#let Vmatrix(..args) = math.mat(delim: "‖", ..args)
#let smallmatrix(..args) = math.mat(delim: none, ..args)
#let rcases(..args) = math.cases(reverse: true, ..args)
#let aligned(..args) = math.mat(delim: none, ..args)
#let gathered(..args) = math.mat(delim: none, ..args)
#let split(..args) = math.mat(delim: none, ..args)
#let mitexarray(arg0: none, ..args) = {
  let _ = arg0
  math.mat(delim: none, ..args)
}
#let substack(..args) = math.mat(delim: none, ..args)

#let mitexdisplay(it) = math.display(it)
#let mitexinline(it) = math.inline(it)
#let mitexscript(it) = math.script(it)
#let mitexscriptscript(it) = math.sscript(it)
#let mitexsqrt(arg0: none, it) = if arg0 == none { math.sqrt(it) } else { math.root(arg0, it) }
#let mitexmathbf(it) = math.bold(math.upright(it))
#let mitexoverbrace(it, ..rest) = math.overbrace(it, ..rest)
#let mitexunderbrace(it, ..rest) = math.underbrace(it, ..rest)
#let mitexoverline(it) = math.overline(it)
#let mitexunderline(it) = math.underline(it)
#let mitexcolor(c, it) = {
  let _ = c
  it
}
#let mitexref(it) = it

#let operatorname(it) = math.op(it)
#let operatornamewithlimits(it) = math.op(it, limits: true)
#let dfrac(a, b) = math.display(math.frac(a, b))
#let tfrac(a, b) = math.inline(math.frac(a, b))
#let cfrac(a, b) = math.display(math.frac(a, b))
#let dbinom(n, k) = math.display(math.binom(n, k))
#let tbinom(n, k) = math.inline(math.binom(n, k))
#let overset(top, base) = math.attach(math.limits(base), t: top)
#let underset(bot, base) = math.attach(math.limits(base), b: bot)
#let stackrel(top, base) = math.attach(math.limits(base), t: top)
#let textbf(it) = strong(it)
#let textit(it) = emph(it)
#let textrm(it) = math.upright(it)
#let texttt(it) = math.mono(it)
#let textsf(it) = math.sans(it)
#let mathbb(it) = math.bb(it)
#let mathcal(it) = math.cal(it)
#let mathfrak(it) = math.frak(it)
#let mathsf(it) = math.sans(it)
#let mathtt(it) = math.mono(it)
#let mathscr(it) = math.cal(it)
#let mathrm(it) = math.upright(it)
#let mathbf(it) = math.bold(it)
#let mathit(it) = math.italic(it)
#let boldsymbol(it) = math.bold(it)
#let bm(it) = math.bold(it)
#let boxed(it) = box(stroke: 0.5pt, inset: 2pt, $#it$)
#let phantom(it) = hide(it)
#let hphantom(it) = box(height: 0pt, hide(it))
#let vphantom(it) = box(width: 0pt, hide(it))
#let smash(it) = it
#let limits(it) = math.limits(it)
#let nolimits(it) = math.scripts(it)
#let varphi = sym.phi
#let varepsilon = sym.epsilon
#let vartheta = sym.theta.alt
#let varkappa = sym.kappa.alt
#let varpi = sym.pi.alt
#let varrho = sym.rho.alt
#let varsigma = sym.sigma.alt
#let emptyset = sym.emptyset
#let varnothing = sym.emptyset
#let zws = sym.zws
#let space = sym.space
#let quad = h(1em)
#let qquad = h(2em)
#let enspace = h(0.5em)
#let thinspace = h(0.167em)
#let medspace = h(0.222em)
#let thickspace = h(0.278em)
#let cdot = sym.dot.c
#let cdots = sym.dots.c
#let ldots = sym.dots.h
#let vdots = sym.dots.v
#let ddots = sym.dots.down
#let infty = sym.infinity
#let leq = sym.lt.eq
#let geq = sym.gt.eq
#let neq = sym.eq.not
#let subseteq = sym.subset.eq
#let supseteq = sym.supset.eq
#let notin = sym.in.not
#let forall = sym.forall
#let exists = sym.exists
#let nexists = sym.exists.not
#let implies = sym.arrow.r.double.long
#let impliedby = sym.arrow.l.double.long
#let iff = sym.arrow.l.r.double.long
#let to = sym.arrow.r
#let gets = sym.arrow.l
#let rightarrow = sym.arrow.r
#let leftarrow = sym.arrow.l
#let leftrightarrow = sym.arrow.l.r
#let mapsto = sym.arrow.r.bar
#let pm = sym.plus.minus
#let mp = sym.minus.plus
#let times = sym.times
#let partial = sym.partial
#let nabla = sym.nabla
#let cap = sym.inter
#let cup = sym.union
#let setminus = sym.without
#let approx = sym.approx
#let equiv = sym.equiv
#let propto = sym.prop
#let perp = sym.perp
#let parallel = sym.parallel
#let langle = sym.chevron.l
#let rangle = sym.chevron.r
#let lceil = sym.ceil.l
#let rceil = sym.ceil.r
#let lfloor = sym.floor.l
#let rfloor = sym.floor.r
#let prod = math.product
#let iint = math.integral.double
#let iiint = math.integral.triple
#let oint = math.integral.cont
#let bigcup = math.union.big
#let bigcap = math.inter.big
#let bigoplus = sym.plus.o.big
#let bigotimes = sym.times.o.big
