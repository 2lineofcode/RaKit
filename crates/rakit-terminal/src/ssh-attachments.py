import os
import shutil
import sys
import tempfile

source = sys.stdin.buffer
count = int.from_bytes(source.read(1), 'big')
if not 1 <= count <= 16:
    sys.exit(1)

folder = tempfile.mkdtemp(prefix='rakit-images-', dir='/tmp')
paths = []
total = 0
complete = False
try:
    for index in range(count):
        head = source.read(5)
        if len(head) != 5:
            raise ValueError
        extension = ('png', 'jpg', 'gif', 'webp', 'tiff', 'bmp', 'ico')[head[0]]
        size = int.from_bytes(head[1:], 'big')
        total += size
        if not size or total > 16 * 1024 * 1024:
            raise ValueError
        path = os.path.join(folder, f'image-{index + 1}.{extension}')
        with open(path, 'xb') as output:
            while size:
                chunk = source.read(min(size, 65536))
                if not chunk:
                    raise ValueError
                output.write(chunk)
                size -= len(chunk)
        paths.append(path)
    if source.read(1):
        raise ValueError
    print('\n'.join(paths), flush=True)
    complete = True
finally:
    if not complete:
        shutil.rmtree(folder)
