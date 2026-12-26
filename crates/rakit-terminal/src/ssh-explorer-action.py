# Adapted from RaKit src-tauri/src/terminal/explorer/remote.sh.
import ctypes
import errno
import os
import stat
import sys
import time
import unicodedata
import uuid


def validate_name(name, limit):
    return (0 < len(name) <= limit and name not in (b'.', b'..') and b'/' not in name
            and not any(unicodedata.category(c) == 'Cc' for c in name.decode('utf-8')))


def inspect(parent, name):
    info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    if not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode)):
        raise ValueError
    return info


def identity(info):
    return f'{info.st_dev}:{info.st_ino}:{info.st_ctime_ns}'.encode('ascii')


def exclusive_move():
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform == 'darwin':
        move, flag = getattr(libc, 'renameatx_np', None), 4  # RENAME_EXCL
    else:
        move, flag = getattr(libc, 'renameat2', None), 1  # RENAME_NOREPLACE
    if move is None:
        raise NotImplementedError
    move.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]

    def rename(source_dir, source, dest_dir, dest):
        if move(source_dir, source, dest_dir, dest, flag):
            code = ctypes.get_errno()
            if code in (errno.ENOSYS, errno.EOPNOTSUPP, errno.EINVAL):
                raise NotImplementedError
            raise OSError(code, os.strerror(code))
    return rename


def folder_size(parent, name, flags):
    deadline = time.monotonic() + 0.5
    count = total = 0
    partial = False

    def walk(parent, name, depth):
        nonlocal count, total, partial
        if depth > 64:
            partial = True
            return
        directory = os.open(name, flags, dir_fd=parent)
        try:
            with os.scandir(directory) as entries:
                for entry in entries:
                    if count >= 20000 or time.monotonic() >= deadline:
                        partial = True
                        raise TimeoutError
                    count += 1
                    try:
                        info = entry.stat(follow_symlinks=False)
                        if stat.S_ISDIR(info.st_mode):
                            walk(directory, entry.name, depth + 1)
                        elif stat.S_ISREG(info.st_mode):
                            total += info.st_size
                    except TimeoutError:
                        raise
                    except OSError:
                        partial = True
        finally:
            os.close(directory)

    try:
        walk(parent, name, 0)
    except TimeoutError:
        pass
    return ('+' if partial else '') + str(total)


def action():
    mode, path, expected, new_name, end = sys.stdin.buffer.read(140000).split(b'\0')
    parts = path.split(b'/') if path else []
    if (end or len(path) > 8192
            or not all(validate_name(part, 8192) for part in parts)):
        return 'invalid'
    if mode == b'save':
        if len(expected) > 65536 or len(new_name) > 65536 or not parts:
            return 'invalid'
    elif len(expected) > 256:
        return 'invalid'
    elif mode in (b'create', b'mkdir', b'rename'):
        if not validate_name(new_name, 255):
            return 'invalid'
    elif mode not in (b'prepare', b'delete', b'size') or new_name:
        return 'invalid'
    if not parts and mode in (b'rename', b'delete'):
        return 'invalid'

    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    parent = os.open(b'.', flags)
    try:
        for part in parts[:-1]:
            child = os.open(part, flags, dir_fd=parent)
            os.close(parent)
            parent = child
        name = parts[-1] if parts else b'.'
        current = inspect(parent, name)
        is_dir = stat.S_ISDIR(current.st_mode)
        if mode == b'size':
            return folder_size(parent, name, flags) if is_dir else current.st_size
        if mode == b'prepare':
            return ('d' if is_dir else 'f') + identity(current).decode('ascii')
        if mode == b'save':
            if is_dir or current.st_nlink != 1 or not current.st_mode & 0o222:
                return 'readonly'

            def unchanged():
                with os.fdopen(os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK,
                                       dir_fd=parent), 'rb') as source:
                    info = os.fstat(source.fileno())
                    return (stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                            and identity(info) == identity(current)
                            and source.read(65537).replace(b'\r\n', b'\n') == expected)

            if not unchanged():
                return 'conflict'
            temporary = b'.rakit-file-' + uuid.uuid4().hex.encode('ascii')
            fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=parent)
            try:
                with os.fdopen(fd, 'wb') as output:
                    # The preview shows CRLF files with LF, so put them back.
                    with os.fdopen(os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK,
                                           dir_fd=parent), 'rb') as source:
                        crlf = b'\r\n' in source.read(65537)
                    output.write(new_name.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
                                 if crlf else new_name)
                    output.flush()
                    os.fchmod(output.fileno(), stat.S_IMODE(current.st_mode) & 0o777)
                    os.fsync(output.fileno())
                if not unchanged():
                    return 'conflict'
                os.replace(temporary, name, src_dir_fd=parent, dst_dir_fd=parent)
                return 'ok'
            finally:
                try:
                    os.unlink(temporary, dir_fd=parent)
                except FileNotFoundError:
                    pass
        if mode in (b'create', b'mkdir'):
            directory = os.open(name, flags, dir_fd=parent)
            try:
                # Sibling creation changes directory ctime; O_EXCL checks the new name.
                if identity(os.fstat(directory)).split(b':')[:2] != expected.split(b':')[:2]:
                    return 'stale'
                if mode == b'mkdir':
                    os.mkdir(new_name, dir_fd=directory)
                else:
                    os.close(os.open(new_name, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o666, dir_fd=directory))
            finally:
                os.close(directory)
            return 'ok'
        if identity(current) != expected:
            return 'stale'
        if mode == b'rename':
            if name == new_name:
                return 'ok'
            try:
                destination = os.stat(new_name, dir_fd=parent, follow_symlinks=False)
            except FileNotFoundError:
                pass
            else:
                # A case-only rename can resolve to the source on a case-insensitive volume.
                if (destination.st_dev, destination.st_ino) != (current.st_dev, current.st_ino):
                    return 'exists'
        rename = exclusive_move()
        stage = b'.rakit-action-' + uuid.uuid4().hex.encode('ascii')
        os.mkdir(stage, 0o700, dir_fd=parent)
        staged = os.open(stage, flags, dir_fd=parent)
        moved = False
        try:
            rename(parent, name, staged, b'entry')
            moved = True
            pinned = inspect(staged, b'entry')
            if (pinned.st_dev, pinned.st_ino) != (current.st_dev, current.st_ino):
                return 'stale'
            if mode == b'rename':
                rename(staged, b'entry', parent, new_name)
            elif is_dir:
                try:
                    os.rmdir(b'entry', dir_fd=staged)
                except OSError as error:
                    if error.errno in (errno.ENOTEMPTY, errno.EEXIST):
                        return 'not-empty'
                    raise
            else:
                os.unlink(b'entry', dir_fd=staged)
            moved = False
            return 'ok'
        finally:
            try:
                if moved:
                    rename(staged, b'entry', parent, name)
                os.rmdir(stage, dir_fd=parent)
            except (OSError, NotImplementedError):
                # The staged entry can survive a failed restore.
                print('preserved', end='')
                sys.exit(0)
            finally:
                os.close(staged)
    finally:
        os.close(parent)


try:
    print(action(), end='')
except FileExistsError:
    print('exists', end='')
except (FileNotFoundError, NotADirectoryError, ValueError):
    print('stale', end='')
except NotImplementedError:
    print('unsupported', end='')
except OSError:
    print('failed', end='')
