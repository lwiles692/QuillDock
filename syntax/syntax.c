#include "syntax.h"
#include <string.h>

typedef uint16_t Unit;
typedef struct {
    const char *title;
    const char *aliases;
    const char *keywords;
} Language;

static const Language languages[QD_MODES] = {
    {"Auto", "", ""},
    {"Text", "text txt plain plaintext md markdown", ""},
    {"JS / TS", "js javascript ts typescript tsx jsx mjs cjs vue svelte",
     "as async await break case catch class const continue debugger declare default delete do else enum "
     "export extends finally for from function get if implements import in instanceof interface keyof let "
     "new of package private protected public readonly return satisfies set static super switch this throw "
     "try type typeof var while with yield"},
    {"Python", "python py python3 py3",
     "and as assert async await break case class continue def del elif else except finally for from global "
     "if import in is lambda match nonlocal not or pass raise return try while with yield"},
    {"Go", "go golang",
     "break case chan const continue default defer else fallthrough for func go goto if import interface map "
     "package range return select struct switch type var"},
    {"Rust", "rs rust",
     "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod "
     "move mut pub ref return self static struct super trait type unsafe use where while yield"},
    {"Swift", "swift",
     "actor as associatedtype async await break case catch class continue default defer do else enum "
     "extension fileprivate final for func guard if import in init internal is let open override private "
     "protocol public repeat return self static struct switch throws throw try typealias var where while "
     "weak some any"},
    {"C / C++", "c cpp c++ cxx h hpp cc objc objective-c",
     "alignas auto break case catch class constexpr const continue default delete do else enum explicit "
     "extern for friend goto if inline namespace new operator override private protected public register "
     "return sizeof static struct switch template this throw try typedef typename union using virtual "
     "volatile while include define ifdef endif pragma"},
    {"Java / C#", "java cs csharp c# kotlin kt",
     "abstract as async await base break case catch class const continue default do else enum extends final "
     "finally for foreach if implements import in instanceof interface internal is namespace new override "
     "package private protected public record return sealed static super switch synchronized this throw "
     "throws try using var while yield"},
    {"Shell", "sh bash shell zsh console fish",
     "case do done elif else esac export fi for function if in local return set then until while source "
     "readonly unset"},
    {"SQL", "sql mysql sqlite postgres postgresql",
     "add all alter and as asc begin between by case commit create cross database default delete desc "
     "distinct drop else end exists explain false foreign from full group having in index inner insert into "
     "is join key left like limit not null offset on or order outer primary references returning right "
     "rollback select set table then true union unique update values view when where with"},
    {"JSON", "json jsonc json5", ""},
    {"YAML", "yaml yml", ""},
    {"HTML", "html htm xml svg", ""},
    {"CSS", "css scss less", ""}};

const char *qd_name(int mode) { return languages[mode >= 0 && mode < QD_MODES ? mode : QD_AUTO].title; }
// RGB, with enough contrast against white and near-black editor surfaces.
uint32_t qd_rgb(int style, int dark) {
    static const uint32_t colors[2][QD_STYLES] = {
        {0x222226, 0x9232a7, 0x087047, 0x647285, 0xaf4a0d, 0x1d55b2, 0x036b83, 0x994054, 0x674bb9},
        {0xf1f1f6, 0xe6a0ff, 0x8fd8ae, 0x9daec2, 0xffb97d, 0x94bcff, 0x68d4e4, 0xff9ea9, 0xc3afff}};
    return colors[dark != 0][style > 0 && style < QD_STYLES ? style : 0];
}

static int digit(Unit c) { return c >= '0' && c <= '9'; }
static int upper(Unit c) { return c >= 'A' && c <= 'Z'; }
static int alpha(Unit c) { return upper(c) || (c >= 'a' && c <= 'z'); }
static int ident(Unit c) { return alpha(c) || digit(c) || c == '_' || c == '$'; }
static int hex(Unit c) { return digit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'); }
static int space(Unit c) { return c == ' ' || c == '\t' || c == 0xfeff; }
static size_t skip(const Unit *s, size_t i, size_t n) {
    while (i < n && space(s[i]))
        i++;
    return i;
}
static int starts(const Unit *s, size_t n, const char *literal) {
    while (*literal) {
        if (!n || *s != (unsigned char)*literal)
            return 0;
        s++;
        literal++;
        n--;
    }
    return 1;
}
// All keywords are short ASCII words. Never fold the user's actual text.
static int member(const Unit *s, size_t len, const char *list, int fold) {
    if (!len || len > 32)
        return 0;
    while (*list) {
        size_t i = 0;
        while (i < len && list[i] && list[i] != ' ') {
            Unit c = s[i];
            if (fold && upper(c))
                c += 32;
            if (c != (unsigned char)list[i])
                break;
            i++;
        }
        if (i == len && (list[i] == ' ' || !list[i]))
            return 1;
        while (*list && *list != ' ')
            list++;
        if (*list)
            list++;
    }
    return 0;
}

static int alias(const Unit *s, size_t n) {
    size_t len = 0;
    while (len < n && !space(s[len]) && s[len] != '{' && s[len] != ',')
        len++;
    for (int i = 1; i < QD_MODES; i++)
        if (member(s, len, languages[i].aliases, 1))
            return i;
    return QD_AUTO;
}

static int lineMode(const Unit *s, size_t n, int previous) {
    if (!n)
        return QD_PLAIN;
    if (s[0] == '<' && n > 1 && (alpha(s[1]) || s[1] == '/' || s[1] == '!'))
        return QD_HTML;
    if (starts(s, n, "#!"))
        return QD_SHELL;
    if (starts(s, n, "#include") || starts(s, n, "#define"))
        return QD_C;
    if (s[0] == '{' || s[0] == '[') {
        size_t p = skip(s, 1, n);
        if (p == n || s[p] == '"' || s[p] == '{' || s[p] == '[' || digit(s[p]))
            return QD_JSON;
    }
    if (starts(s, n, "//") || starts(s, n, "/*"))
        return QD_WEB;
    if (starts(s, n, "-- "))
        return QD_SQL;
    if ((s[0] == '.' || s[0] == '#') && n > 1 && !space(s[1])) {
        for (size_t i = 1; i < n; i++) {
            if (s[i] == '{')
                return QD_CSS;
        }
    }
    if (s[0] == '#' && (previous == QD_PYTHON || previous == QD_SHELL || previous == QD_YAML))
        return previous;
    if (s[0] == '#' || s[0] == '`' || (s[0] >= 0x3000 && s[0] != 0xfeff))
        return QD_PLAIN;
    size_t w = 0;
    while (w < n && ident(s[w]))
        w++;
    size_t k = skip(s, w, n);
    if (member(s, w, "select insert update delete alter create drop explain", 1) && k < n)
        return QD_SQL;
    if (previous == QD_SQL && member(s, w, languages[QD_SQL].keywords, 1))
        return QD_SQL;
    if (member(s, w, "async", 0) && starts(s + k, n - k, "def "))
        return QD_PYTHON;
    if (member(s, w, "def elif except pass raise lambda print", 0) ||
        (member(s, w, "from for while if class", 0) && s[n - 1] == ':'))
        return QD_PYTHON;
    if (member(s, w, "fn impl pub use mod trait match", 0))
        return QD_RUST;
    if (member(s, w, "package defer go", 0))
        return QD_GO;
    if (member(s, w, "func guard protocol extension", 0))
        return previous == QD_GO ? QD_GO : QD_SWIFT;
    if (member(s, w, "const let var async function export interface await", 0) && k < n)
        return previous == QD_RUST || previous == QD_SWIFT || previous == QD_GO ? previous : QD_WEB;
    if (member(s, w, "echo cd sudo curl git npm pnpm yarn docker pip printf mkdir chmod grep ls cat", 0))
        return QD_SHELL;
    if (member(s, w, "public private protected namespace static", 0))
        return QD_JAVA;
    if (member(s, w, "int void unsigned struct typedef", 0))
        return QD_C;
    if (member(s, w, "import from", 0) && k < n)
        return previous == QD_GO || previous == QD_SWIFT ? previous : QD_PYTHON;
    if (w) {
        size_t keyEnd = w;
        while (keyEnd < n && (ident(s[keyEnd]) || s[keyEnd] == '-'))
            keyEnd++;
        keyEnd = skip(s, keyEnd, n);
        if (keyEnd < n && s[keyEnd] == ':' &&
            (keyEnd + 1 == n || (s[keyEnd + 1] != '/' && s[keyEnd + 1] != ':')))
            return previous == QD_CSS ? QD_CSS : QD_YAML;
    }
    if (member(s, w,
               "return throw break continue else try catch for while if switch class case type async new",
               0) ||
        starts(s, n, "@") || starts(s, n, "$") || starts(s, n, "}"))
        return previous > QD_PLAIN ? previous : QD_WEB;
    if (starts(s, n, "\"") && previous == QD_JSON)
        return QD_JSON;
    if (!w || digit(s[0]))
        return QD_PLAIN;
    for (size_t i = w; i < n; i++) {
        if (s[i] == '(' || (s[i] == '=' && i + 1 < n) || s[i] == '{' || (s[i] == ';' && i + 1 == n))
            return previous > QD_PLAIN ? previous : QD_WEB;
        if (s[i] >= 0x3000 || s[i] == '`' || s[i] == '/' || s[i] == ':')
            break;
    }
    return QD_PLAIN;
}

static int wordKind(const Unit *s, size_t len, int mode, Unit next, Unit prev, int first) {
    if (mode == QD_HTML)
        return prev == '<' || prev == '/' || prev == '!' ? QD_KEYWORD : next == '=' ? QD_KEY : QD_TEXT;
    if (next == ':' && (mode == QD_YAML || mode == QD_CSS || mode == QD_WEB))
        return QD_KEY;
    if (member(s, len, "true false null nil none undefined nullptr nan infinity", 1))
        return QD_NUMBER;
    if (mode == QD_JSON || mode == QD_YAML)
        return QD_TEXT;
    if (member(s, len, languages[mode].keywords, mode == QD_SQL))
        return QD_KEYWORD;
    if (mode == QD_SHELL)
        return s[0] == '$' ? QD_TYPE : first ? QD_CALL : QD_TEXT;
    if (mode != QD_SQL &&
        member(s, len,
               "void string number boolean object unknown any never bool str char long int int8 int16 int32 "
               "int64 uint uint8 uint16 uint32 uint64 float double float32 float64 byte short signed "
               "unsigned usize u8 u32 u64 i32 i64 f32 f64 rune error",
               0))
        return QD_TYPE;
    if (next == '(' || (mode == QD_RUST && next == '!'))
        return QD_CALL;
    if (prev == '@' || (mode != QD_SQL && upper(s[0])))
        return QD_TYPE;
    return QD_TEXT;
}

static size_t numberEnd(const Unit *s, size_t i, size_t n) {
    if (i + 1 < n && s[i] == '0' &&
        (s[i + 1] == 'x' || s[i + 1] == 'X' || s[i + 1] == 'b' || s[i + 1] == 'o')) {
        i += 2;
        while (i < n && (hex(s[i]) || s[i] == '_'))
            i++;
        return i;
    }
    while (i < n && (digit(s[i]) || s[i] == '_'))
        i++;
    if (i + 1 < n && s[i] == '.' && digit(s[i + 1])) {
        i++;
        while (i < n && (digit(s[i]) || s[i] == '_'))
            i++;
    }
    if (i < n && (s[i] == 'e' || s[i] == 'E')) {
        size_t j = i + 1;
        if (j < n && (s[j] == '+' || s[j] == '-'))
            j++;
        if (j < n && digit(s[j])) {
            i = j;
            while (i < n && digit(s[i]))
                i++;
        }
    }
    return i;
}

typedef struct {
    int mode;
    Unit quote;
    int triple;
    int comment;
} Lex;
static void code(const Unit *s, size_t n, uint8_t *out, int mode, Lex *state) {
    int hash = mode == QD_PYTHON || mode == QD_SHELL || mode == QD_YAML;
    int slash = !hash && mode != QD_SQL && mode != QD_HTML;
    size_t first = skip(s, 0, n);
    for (size_t i = first; i < n;) {
        size_t begin = i;
        Unit c = s[i], d = i + 1 < n ? s[i + 1] : 0;
        int kind = QD_TEXT;
        if (!state->quote && !state->comment) {
            if ((slash && c == '/' && d == '/') || (hash && c == '#') ||
                (mode == QD_SQL && c == '-' && d == '-')) {
                memset(out + i, QD_COMMENT, n - i);
                break;
            }
            if ((slash || mode == QD_SQL) && c == '/' && d == '*') {
                state->comment = 1;
                i += 2;
            } else if (mode == QD_HTML && starts(s + i, n - i, "<!--")) {
                state->comment = 2;
                i += 4;
            } else if (c == '"' || c == '\'' ||
                       (c == '`' &&
                        (mode == QD_WEB || mode == QD_GO || mode == QD_SQL || mode == QD_SHELL))) {
                state->quote = c;
                state->triple =
                    (mode == QD_PYTHON || mode == QD_SWIFT) && i + 2 < n && d == c && s[i + 2] == c;
                i += state->triple ? 3 : 1;
            }
        }
        if (state->comment) {
            const char *end = state->comment == 2 ? "-->" : "*/";
            while (i < n && !starts(s + i, n - i, end))
                i++;
            if (i < n) {
                i += strlen(end);
                state->comment = 0;
            }
            kind = QD_COMMENT;
        } else if (state->quote) {
            Unit q = state->quote;
            while (i < n) {
                if (s[i] == '\\' && i + 1 < n && !(mode == QD_GO && q == '`')) {
                    i += 2;
                    continue;
                }
                if (s[i] == q && (!state->triple || (i + 2 < n && s[i + 1] == q && s[i + 2] == q))) {
                    i += state->triple ? 3 : 1;
                    state->quote = 0;
                    break;
                }
                i++;
            }
            if (q != '`' && !state->triple)
                state->quote = 0;
            size_t after = skip(s, i, n);
            kind = after < n && s[after] == ':' && (mode == QD_JSON || mode == QD_WEB || mode == QD_YAML)
                       ? QD_KEY
                       : QD_STRING;
        } else if (mode == QD_CSS && c == '#' && hex(d)) {
            i++;
            while (i < n && hex(s[i]))
                i++;
            kind = QD_NUMBER;
        } else if (digit(c)) {
            i = numberEnd(s, i, n);
            kind = QD_NUMBER;
        } else if (ident(c)) {
            while (i < n &&
                   (ident(s[i]) || (s[i] == '-' && (mode == QD_YAML || mode == QD_CSS || mode == QD_HTML))))
                i++;
            size_t after = skip(s, i, n);
            kind = wordKind(s + begin, i - begin, mode, after < n ? s[after] : 0, begin ? s[begin - 1] : 0,
                            begin == first);
        } else {
            i++;
        }
        if (kind != QD_TEXT)
            memset(out + begin, kind, i - begin);
    }
}

static void inlineCode(const Unit *s, size_t n, uint8_t *out) {
    size_t i = 0;
    while (i < n) {
        if (s[i] != '`') {
            i++;
            continue;
        }
        size_t start = i++;
        while (i < n && s[i] != '`')
            i++;
        if (i < n) {
            i++;
            memset(out + start, QD_MARK, i - start);
        }
    }
}
static size_t fenceLength(const Unit *s, size_t i, size_t n) {
    if (i >= n || (s[i] != '`' && s[i] != '~'))
        return 0;
    size_t j = i + 1;
    while (j < n && s[j] == s[i])
        j++;
    return j - i >= 3 ? j - i : 0;
}
static size_t lineEnd(const Unit *s, size_t i, size_t n) {
    while (i < n && s[i] != '\r' && s[i] != '\n')
        i++;
    return i;
}
static int hasFences(const Unit *s, size_t n) {
    for (size_t i = 0; i < n;) {
        if (fenceLength(s, skip(s, i, n), n))
            return 1;
        i = lineEnd(s, i, n) + 1;
    }
    return 0;
}

void qd_highlight(const Unit *src, size_t length, uint8_t *styles, int mode) {
    if (!length)
        return;
    memset(styles, 0, length);
    if (mode == QD_PLAIN || mode < 0 || mode >= QD_MODES)
        return;
    const int fenced = mode == QD_AUTO && hasFences(src, length);
    size_t open = 0;
    Unit fence = 0;
    int forced = mode;
    Lex lex = {0};
    for (size_t start = 0; start < length;) {
        size_t end = lineEnd(src, start, length);
        const Unit *s = src + start;
        uint8_t *out = styles + start;
        size_t n = end - start;
        start = end + 1;
        if (start < length && src[end] == '\r' && src[start] == '\n')
            start++;
        size_t p = skip(s, 0, n);
        if (p == n)
            continue;
        if (fenced) {
            size_t marks = fenceLength(s, p, n);
            if (marks && !open) {
                open = marks;
                fence = s[p];
                size_t tag = skip(s, p + marks, n);
                forced = alias(s + tag, n - tag);
                memset(out + p, QD_MARK, n - p);
                memset(&lex, 0, sizeof(lex));
                continue;
            } else if (open && marks >= open && s[p] == fence && skip(s, p + marks, n) == n) {
                open = 0;
                memset(out + p, QD_MARK, marks);
                continue;
            } else if (!open) {
                inlineCode(s, n, out);
                continue;
            }
        }
        if (forced == QD_PLAIN)
            continue;
        int lang = forced;
        if (lang == QD_AUTO) {
            lang = (lex.quote || lex.comment) ? lex.mode : lineMode(s + p, n - p, lex.mode);
            if (lang == QD_PLAIN && open)
                lang = lex.mode > QD_PLAIN ? lex.mode : QD_WEB;
            if (lang == QD_PLAIN) {
                inlineCode(s, n, out);
                continue;
            }
        }
        lex.mode = lang;
        code(s, n, out, lang, &lex);
    }
}
