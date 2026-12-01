/** Descriptor-relative file operations run inside the sandbox; no path-check/use gap. */
export const FILE_HELPER = `import os, sys, stat
operation, path, limit, mode = sys.argv[1:]
limit, mode = int(limit), int(mode)
parts = [p for p in path.split("/") if p]
if not path.startswith("/") or any(p in (".", "..") for p in parts): raise ValueError("invalid path")
fd = os.open("/", os.O_RDONLY | os.O_DIRECTORY)
try:
 for part in parts[:-1]:
  next_fd = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
  os.close(fd)
  fd = next_fd
 if operation == "write":
  out = os.open(parts[-1], os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, mode, dir_fd=fd)
  with os.fdopen(out, "wb") as target:
   while True:
    data = sys.stdin.buffer.read(65536)
    if not data: break
    target.write(data)
 elif operation in ("read", "read-stream"):
  out = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
  try:
   if not stat.S_ISREG(os.fstat(out).st_mode): raise ValueError("not regular")
   data = bytearray()
   total = 0
   while True:
    chunk = os.read(out, min(65536, limit + 1 - total))
    if not chunk: break
    total += len(chunk)
    if total > limit: raise ValueError("too large")
    if operation == "read-stream": sys.stdout.buffer.write(chunk)
    else: data.extend(chunk)
   if operation == "read": sys.stdout.buffer.write(data)
  finally: os.close(out)
 else: raise ValueError("unknown operation")
finally: os.close(fd)
`;
