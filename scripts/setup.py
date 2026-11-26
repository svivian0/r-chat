#!/usr/bin/env python3
"""Create an ignored local environment, without overwriting existing credentials."""
from pathlib import Path
import os
import secrets

root = Path(__file__).resolve().parent.parent
env = root / '.env'
try:
    fd = os.open(env, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
except FileExistsError:
    print('.env já existe; nenhuma credencial foi alterada.')
else:
    password = secrets.token_urlsafe(24)
    content = (root / '.env.example').read_text().replace('MASTER_PASSWORD=\n', f'MASTER_PASSWORD={password}\n')
    with os.fdopen(fd, 'w') as file:
        file.write(content)
    print('.env criado com permissão 600. Login inicial: @master')
    print('A senha gerada está em MASTER_PASSWORD no arquivo .env.')
(root / 'data').mkdir(mode=0o700, exist_ok=True)
