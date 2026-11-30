"""The environment every external program the helper starts gets (task 014, 013 review-4 M2).

The front end tells the helper who it is through ``HEARTHWIRE_*`` variables
(``HEARTHWIRE_FRONTEND``, ``HEARTHWIRE_RUN``, ``HEARTHWIRE_APPLET``; see
``frontend.py``). They are for the helper only, so ``child_environment`` takes
every one of them out of the copy a child gets: gocryptfs and what it runs
(the dialog, the ``-passwd`` relay and its dialog, the wallet or Secret Service
tool), fusermount3, secret-tool, busctl, openssl, kwallet-query, qdbus, cmp,
kdialog and the login shell. No child needs them: the front end reaches the
children only through their argv, and the worker (``worker.py``) is a fork of
the helper, not a program started here. The helper's own environment is
never changed.

Only ``os`` is imported, so every module may use this one without an import cycle.
"""

from __future__ import annotations

import os
from collections.abc import Mapping
from typing import Optional

PREFIX = "HEARTHWIRE_"


def child_environment(environ: Optional[Mapping[str, str]] = None) -> dict[str, str]:
    """A copy of ``environ`` (default: this process's) without any ``HEARTHWIRE_*`` variable."""
    values = os.environ if environ is None else environ
    return {key: value for key, value in values.items() if not key.startswith(PREFIX)}


__all__ = ["PREFIX", "child_environment"]
