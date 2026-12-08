//! The child loads `scripts/judge-verus.py` from the supplied root.

/// The question, run as `python3 -I -B -c QUESTION <root> <answers>`.
///
/// It writes its answers to the descriptor `<answers>`, which it makes close-on-exec; descriptor 1 is
/// standard error from the child's start, and `sys.stdout` is `sys.stderr`, so what a loaded file
/// prints reaches standard error in order. It reads its requests on a descriptor of its own and
/// points descriptor 0 and `sys.stdin` at the null device, so a loaded file and its children read no
/// request.
///
/// At the end of its input the question exits 0; an interrupt ends it with exit status 130, and a
/// closed answer descriptor or a request line without its line feed with exit status 1, each without
/// a traceback.
pub(super) const QUESTION: &str = r#"import importlib.util, json, os, re, sys
from pathlib import Path
answers = int(sys.argv[2])
os.set_inheritable(answers, False)
sys.stdout = sys.stderr
requests = os.fdopen(os.dup(0), 'rb')
sys.stdin = open(os.devnull)
os.dup2(sys.stdin.fileno(), 0)
root = Path(sys.argv[1])
pair = re.compile('[\ud800-\udbff][\udc00-\udfff]')
def paired(value):
    if isinstance(value, str):
        return pair.search(value) is not None
    if isinstance(value, dict):
        return any(paired(key) or paired(item) for key, item in value.items())
    if isinstance(value, list):
        return any(paired(item) for item in value)
    return False
def say(answer):
    if paired(answer):
        answer = {'n': answer['n'], 'failed': {'kind': 'pair'}}
    data = (json.dumps(answer) + '\n').encode()
    try:
        while data:
            data = data[os.write(answers, data):]
    except BrokenPipeError:
        raise SystemExit(1)
def raised(error, caught=True):
    if not caught:
        text = format(error)
    else:
        try:
            text = format(error)
        except (Exception, SystemExit) as second:
            return {'kind': 'rendering', 'class': type(second).__name__, 'text': format(second)}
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
    global judge
    relative = 'scripts/judge-verus.py'
    try:
        judge = module_of(relative, 'model_links_judge')
    except (Exception, SystemExit) as error:
        failed = raised(error)
        if failed['kind'] != 'rendering':
            failed = {'text': failed['text']}
        say({'n': 0, 'failed': {'file': relative, **failed}})
        return False
    say({'n': 0, 'ok': None})
    return True
def file(request):
    try:
        resolved = Path(os.fsdecode(request['resolved'].encode('utf-8', 'surrogateescape')))
        code = judge.code_text(judge.source_text(resolved), request['cited'])
    except Exception as error:
        return {'step': 'read', 'failed': raised(error)}
    except SystemExit as error:
        return {'step': 'read', 'failed': raised(error, False)}
    if not isinstance(code, str):
        return {'step': 'read', 'failed': typed(code)}
    try:
        masked = judge.masked_literals(code)
    except Exception as error:
        return {'step': 'mask', 'failed': raised(error)}
    except SystemExit as error:
        return {'step': 'mask', 'failed': raised(error, False)}
    if not isinstance(masked, str):
        return {'step': 'mask', 'failed': typed(masked)}
    return {'ok': {'code': code, 'masked': masked}}
asks = {'file': file}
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
"#;
