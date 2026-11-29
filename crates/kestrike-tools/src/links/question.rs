//! The Python text of the child: it loads the runner and the judge of the root it is given and answers
//! one JSON request a line.
//!
//! The text holds no rule of `tla/check.py` or `scripts/judge-verus.py`: it calls their functions and
//! reports what each call returned or raised. It stands in Rust source until those two files are Rust.

/// The question, run as `python3 -I -B -c QUESTION <root>`.
///
/// It keeps descriptor 1 for its answers under a new descriptor, which `os.dup` makes close-on-exec,
/// and points descriptor 1 and `sys.stdout` at standard error, so what a loaded file prints reaches
/// standard error. It reads its requests on a descriptor of its own and points descriptor 0 and
/// `sys.stdin` at the null device, so a loaded file and its children read no request. It loads `tla/check.py` as the module `model_links_runner` and, only where that
/// loaded, `scripts/judge-verus.py` as `model_links_judge`, each entered in `sys.modules` before it
/// runs, and answers with number 0: `ok`, or the file whose load raised an `Exception` or a
/// `SystemExit` with `str(error)`; after a failed load it reads nothing. It then reads one JSON request
/// a line and writes one JSON answer a line that repeats the request's `n`. Each step that calls the
/// runner or the judge catches `Exception` and `SystemExit` and answers with the kind, the class name and
/// `str(error)`; a result of another type than the check reads is a failed step of the kind `type`
/// with the name of the type found; an error raised while the question reads a result of
/// `definitions` names the type of the whole result. In `cases`, a coverage name that is no text
/// raises a `TypeError` inside the step instead. A `definitions` step that gives no value leaves no
/// pattern for `identifiers`. The path of `file` is opened as the bytes the request's text stands
/// for. At the end of its input it exits 0; an interrupt ends it with exit status 130, and a closed
/// answer descriptor or a request cut short by the caller's end with exit status 1, each without a
/// traceback.
pub(super) const QUESTION: &str = r#"import importlib.util, json, os, sys
from collections.abc import Mapping
from pathlib import Path
answers = os.dup(1)
os.dup2(2, 1)
sys.stdout = sys.stderr
requests = os.fdopen(os.dup(0), 'rb')
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
sys.stdin = open(os.devnull)
root = Path(sys.argv[1])
identifier = None
def say(answer):
    data = (json.dumps(answer) + '\n').encode()
    while data:
        data = data[os.write(answers, data):]
def raised(error):
    try:
        text = str(error)
    except (Exception, SystemExit) as second:
        return raised(second)
    kind = 'exception' if isinstance(error, Exception) else 'exit'
    return {'kind': kind, 'class': type(error).__name__, 'text': text}
def typed(value):
    return {'kind': 'type', 'class': type(value).__name__}
def module_of(relative, name):
    spec = importlib.util.spec_from_file_location(name, root / relative)
    if spec is None or spec.loader is None:
        raise ImportError('no module loader takes the path')
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module
def started():
    global runner, judge
    relative = 'tla/check.py'
    try:
        runner = module_of(relative, 'model_links_runner')
        relative = 'scripts/judge-verus.py'
        judge = module_of(relative, 'model_links_judge')
    except (Exception, SystemExit) as error:
        say({'n': 0, 'failed': {'file': relative, 'text': str(error)}})
        return False
    say({'n': 0, 'ok': None})
    return True
def shown(found):
    if not isinstance(found, Mapping):
        return {'failed': typed(found)}
    for name in found:
        if not isinstance(name, str):
            return {'failed': typed(name)}
    if 'Next' not in found:
        return {'ok': {'names': [*found], 'next': None}}
    entry = found['Next']
    if not isinstance(entry, (tuple, list)) or len(entry) < 3 or not isinstance(entry[2], str):
        return {'failed': typed(entry)}
    return {'ok': {'names': [*found], 'next': entry[2]}}
def definitions(request):
    global identifier
    identifier = None
    try:
        found = runner.definitions(request['text'])
        read = runner.IDENTIFIER
    except (Exception, SystemExit) as error:
        return {'failed': raised(error)}
    try:
        answer = shown(found)
    except (Exception, SystemExit):
        answer = {'failed': typed(found)}
    if 'ok' in answer:
        identifier = read
    return answer
def identifiers(request):
    lists = []
    for text in request['texts']:
        try:
            found = identifier.findall(text)
            names = [*found] if isinstance(found, list) else None
        except (Exception, SystemExit) as error:
            return {'failed': raised(error)}
        if names is None:
            return {'failed': typed(found)}
        odd = [name for name in names if not isinstance(name, str)]
        if odd:
            return {'failed': typed(odd[0])}
        lists.append(names)
    return {'ok': lists}
def cases(request):
    name, rows = request['name'], []
    try:
        for case in runner.cases():
            if case.target == name and runner.exit_status(case.expected) == 0:
                rows.append([*case.coverage])
                set(rows[-1])
                for action in rows[-1]:
                    if not isinstance(action, str):
                        raise TypeError('a coverage name is a ' + type(action).__name__)
            else:
                rows.append(None)
    except (Exception, SystemExit) as error:
        return {'failed': raised(error)}
    return {'ok': rows}
def file(request):
    try:
        resolved = Path(os.fsdecode(request['resolved'].encode('utf-8', 'surrogateescape')))
        code = judge.code_text(judge.source_text(resolved), request['cited'])
    except (Exception, SystemExit) as error:
        return {'step': 'read', 'failed': raised(error)}
    if not isinstance(code, str):
        return {'step': 'read', 'failed': typed(code)}
    try:
        masked = judge.masked_literals(code)
    except (Exception, SystemExit) as error:
        return {'step': 'mask', 'failed': raised(error)}
    if not isinstance(masked, str):
        return {'step': 'mask', 'failed': typed(masked)}
    return {'ok': {'code': code, 'masked': masked}}
asks = {'definitions': definitions, 'identifiers': identifiers, 'cases': cases, 'file': file}
try:
    if started():
        for line in iter(requests.readline, b''):
            if not line.endswith(b'\n'):
                raise SystemExit(1)
            try:
                request = json.loads(line)
            except ValueError:
                raise SystemExit(1)
            say({'n': request['n'], **asks[request['ask']](request)})
except KeyboardInterrupt:
    raise SystemExit(130)
except BrokenPipeError:
    raise SystemExit(1)
"#;
