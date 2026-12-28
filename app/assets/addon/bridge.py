# Runs one command of an addon, for AniNim (see src/python.rs). The scene stays in the app: each
# function of `aninim` is a line of JSON sent out and a line read back.
def _main():
    import json, os, sys, threading, types

    # The exchange keeps the first input and output; the addon gets others, so that what it (or a
    # program it starts) prints cannot get mixed in.
    inp, out = os.fdopen(os.dup(0), "rb"), os.fdopen(os.dup(1), "wb")
    null = os.open(os.devnull, os.O_RDWR)
    for fd in (0, 1, 2):
        os.dup2(null, fd)
    lock = threading.RLock()

    class Error(Exception):
        """Something the scene refuses."""

    class Stop(BaseException):
        pass

    class Ref:
        __slots__ = ("id",)

        def __init__(self, id):
            self.id = id

        def __eq__(self, other):
            return type(other) is type(self) and other.id == self.id

        def __hash__(self):
            return hash((type(self).__name__, self.id))

        def __repr__(self):
            return "<%s %s>" % (type(self).__name__, self.id)

    class Layer(Ref):
        __slots__ = ()

    class Effect(Ref):
        __slots__ = ()

    def plain(x):
        if isinstance(x, Ref):
            return {type(x).__name__.lower(): x.id}
        if hasattr(x, "tolist"):  # numpy
            return x.tolist()
        try:
            return list(x)
        except TypeError:
            raise TypeError("%s cannot be given to AniNim" % type(x).__name__) from None

    def seen(d):
        if len(d) == 1:
            if "layer" in d:
                return Layer(d["layer"])
            if "effect" in d:
                return Effect(d["effect"])
        return d

    def send(m):
        try:
            t = json.dumps(m, default=plain, allow_nan=False)
        except ValueError:
            raise Error("a number here has no value (nan or infinite)") from None
        with lock:
            out.write(t.encode("ascii") + b"\n")
            out.flush()

    def ask(name, args):
        with lock:
            send({"call": name, "args": args})
            line = inp.readline()
        if not line:
            os._exit(1)
        r = json.loads(line, object_hook=seen)
        if "error" in r:
            raise Error(r["error"])
        return r["ok"]

    def function(name):
        def f(*args):
            return ask(name, args)

        f.__name__ = f.__qualname__ = name
        return f

    class Out:
        encoding = "utf-8"
        rest = ""

        def write(self, s):
            lines = (self.rest + s).split("\n")
            self.rest = lines.pop()
            for x in lines:
                send({"print": x})
            return len(s)

        def flush(self):
            pass

        def isatty(self):
            return False

        def end(self):
            if self.rest:
                self.write("\n")

    def stop(text=""):
        raise Stop(str(text))

    go = json.loads(inp.readline())
    path = go["path"]
    said = sys.stdout = sys.stderr = Out()
    aninim = types.ModuleType("aninim", "The scene open in AniNim. The guide is addons/guide.html.")
    for n in go["functions"]:
        setattr(aninim, n, function(n))
    aninim.print, aninim.stop, aninim.Error, aninim.Layer, aninim.Effect = print, stop, Error, Layer, Effect
    sys.modules["aninim"] = aninim
    # The other .py files of the addon can be imported.
    sys.path.append(os.path.dirname(path))
    os.chdir(os.path.dirname(path))
    end = {"done": True}
    try:
        module = types.ModuleType("addon")
        module.__file__ = path
        sys.modules["addon"] = module
        exec(compile(go["text"], path, "exec"), module.__dict__)
        run = getattr(module, go["run"], None)
        if not callable(run):
            raise Error("there is no function %s in this file" % go["run"])
        run(types.SimpleNamespace(**go["params"]))
    except Stop as e:
        end = {"fail": str(e), "line": 0}
    except SystemExit:
        pass
    except BaseException as e:
        line, where = 0, None
        if isinstance(e, SyntaxError):
            line, where = e.lineno or 0, e.filename
            text = "%s" % e.msg
        else:
            t = e.__traceback__
            while t:
                if t.tb_frame.f_code.co_filename == path:
                    line, where = t.tb_lineno, path
                t = t.tb_next
            text = str(e) if isinstance(e, Error) else "%s: %s" % (type(e).__name__, e)
        if where and where != path:
            text = "%s, line %s: %s" % (os.path.basename(where), line, text)
            line = 0
        end = {"fail": text, "line": line}
    said.end()
    send(end)
    os._exit(0)


_main()
