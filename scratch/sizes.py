# Bytes per crate from a program's symbol table, and repository files embedded in it.
import collections, os, re, subprocess, sys
STD = {"core", "alloc", "std", "serde", "serde_core", "serde_json", "hashbrown", "compiler_builtins"}
HEAD = re.compile(r"(?<![\w:])([a-z_][a-z0-9_]*)::")

def crate(name):
    heads = HEAD.findall(name)
    if not heads:
        return "C, assembly, and other non-Rust symbols"
    for h in heads:
        if h not in STD:
            return h
    return "std, serde, and serde_json (own code)"

def main(path, repo):
    out = subprocess.run(["nm", "-C", "-S", "--radix=d", path], capture_output=True, text=True, errors="replace").stdout
    total = collections.Counter()
    seen = set()
    for line in out.splitlines():
        p = line.split(" ", 3)
        if len(p) < 4 or not p[1].isdigit():
            continue
        addr, size, kind, name = p
        if kind in "bBU" or (addr, size) in seen:  # zero-filled memory is not in the file
            continue
        seen.add((addr, size))
        total[crate(name)] += int(size)
    print(f"== {os.path.basename(path)}: {os.path.getsize(path)} bytes, {sum(total.values())} in named symbols")
    for name, size in total.most_common(25):
        print(f"{size:>12}  {name}")
    print(subprocess.run(["size", "-A", "-d", path], capture_output=True, text=True).stdout)
    blob = open(path, "rb").read()
    files = subprocess.run(["git", "-C", repo, "ls-files"], capture_output=True, text=True).stdout.splitlines()
    if not files:  # a copy of the tree without its .git
        files = [os.path.relpath(os.path.join(d, f), repo) for d, subs, names in os.walk(repo)
                 if not {"size-run", "target", ".git"} & set(os.path.relpath(d, repo).split(os.sep)) for f in names]
    held = []
    for f in files:
        full = os.path.join(repo, f)
        if f.endswith(".rs") or "/tests/" in f or not os.path.isfile(full):
            continue
        n = os.path.getsize(full)
        if n >= 8192 and blob.find(open(full, "rb").read()) >= 0:
            held.append((n, f))
    print("Repository files held in the program:", sum(n for n, _ in held))
    for n, f in sorted(held, reverse=True)[:20]:
        print(f"{n:>12}  {f}")

main(sys.argv[1], sys.argv[2])
