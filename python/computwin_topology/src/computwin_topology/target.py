"""Programmatic native target queries through one persistent computwin process.

The CLI owns decoding, authority, indexing and freshness. This module never
loads the system model itself and never starts an MCP server.
"""
from __future__ import annotations

import json
import hashlib
import re
from pathlib import Path
import queue
import subprocess
import threading
from typing import Any

# Every format, receipt, protocol and query contract is version 1 and nothing else is
# accepted: a change edits the format in place (RT-ARCH-810).
FORMAT_VERSION = 1
# Development query contract version of query payloads and exported records.
QUERY_CONTRACT_VERSION = 1
# Version of the line protocol of `computwin target session`.
PROTOCOL_VERSION = 1


class TargetError(RuntimeError):
    """A target failure; code is absent for local transport failures."""

    def __init__(self, *args: object, code: str | None = None):
        super().__init__(*args)
        self.code = code


def unsupported_format(what: str, found: object, accepted: object) -> str:
    """The one message every reader gives for a format or version it does not accept."""
    return f'unsupported {what} format: found {found}, accepted {accepted}'


def _admit_version(what: str, found: object, accepted: int = FORMAT_VERSION) -> None:
    """Accept only the integer `accepted`; a boolean or any other value is rejected."""
    if type(found) is not int or found != accepted:
        raise TargetError(unsupported_format(what, found, accepted))


def _admit_document(what: str, document: dict[str, Any], format_id: str) -> None:
    """Accept only `format_id` at version 1; anything else is rejected, never converted."""
    if document.get('format') != format_id:
        raise TargetError(unsupported_format(what, document.get('format'), format_id))
    _admit_version(what, document.get('version'))


def _export_evidence_ok(evidence: Any) -> bool:
    """The evidence an export publishes beside itself for its source references."""
    return (isinstance(evidence, dict)
            and isinstance(evidence.get('path'), str)
            and isinstance(evidence.get('uri'), str) and evidence['uri'].startswith('file://')
            and type(evidence.get('bytes')) is int and evidence['bytes'] >= 0
            and isinstance(evidence.get('sha256'), str) and evidence['sha256'].startswith('sha256:'))


class TargetSession:
    """Single-caller session. Optional timeout applies to each response wait."""

    def __init__(self, model: str | Path, *, executable: str = 'computwin',
                 timeout: float | None = None, frozen: bool = False):
        if type(frozen) is not bool:
            raise TypeError('frozen must be a boolean')
        self._timeout = timeout
        self._sequence = 0
        self._closed = False
        self._responses: queue.Queue[str | None] = queue.Queue()
        self.process = subprocess.Popen(
            [executable, 'target', 'session', str(model), *(['--frozen'] if frozen else [])],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True, encoding='utf-8', bufsize=1,
        )
        self._reader = threading.Thread(target=self._read_output, daemon=True)
        self._reader.start()
        try:
            ready = self._receive()
            if ready.get('status') != 'ready' or not isinstance(ready.get('target'), dict):
                raise TargetError('target process did not publish a ready snapshot')
            if frozen and ready.get('snapshot_mode') != 'frozen':
                raise TargetError('target did not confirm frozen snapshot mode')
            if not frozen and ready.get('snapshot_mode', 'strict') != 'strict':
                raise TargetError('target did not confirm strict snapshot mode')
            snapshot = ready['target'].get('snapshot')
            if not isinstance(snapshot, dict):
                raise TargetError('target process did not publish a ready snapshot')
            self._snapshot = snapshot
        except BaseException:
            self._shutdown()
            raise

    def _read_output(self) -> None:
        try:
            assert self.process.stdout is not None
            for line in self.process.stdout:
                self._responses.put(line)
        finally:
            self._responses.put(None)

    def _receive(self) -> dict[str, Any]:
        try:
            line = self._responses.get(timeout=self._timeout)
        except queue.Empty as error:
            raise TargetError('target response timed out') from error
        if line is None:
            raise TargetError('target process closed its output')
        try:
            value = json.loads(line)
        except ValueError as error:
            raise TargetError('target returned invalid JSON') from error
        if not isinstance(value, dict):
            raise TargetError(unsupported_format('target protocol', type(value).__name__, 'object'))
        _admit_version('target protocol', value.get('protocol_version'), PROTOCOL_VERSION)
        return value

    def _call(self, operation: str, arguments: dict[str, Any]) -> dict[str, Any]:
        if self._closed:
            raise TargetError('target session is closed')
        next_sequence = self._sequence + 1
        payload = json.dumps({
            'protocol_version': PROTOCOL_VERSION, 'id': next_sequence,
            'operation': operation, 'arguments': arguments,
        }, allow_nan=False) + '\n'
        self._sequence = next_sequence
        try:
            assert self.process.stdin is not None
            self.process.stdin.write(payload)
            self.process.stdin.flush()
            response = self._receive()
            if type(response.get('id')) is not int or response.get('id') != self._sequence:
                raise TargetError('target response ID mismatch')
        except BaseException:
            self._shutdown()
            raise
        if response.get('status') == 'error':
            failure = response.get('error')
            if (not isinstance(failure, dict) or not isinstance(failure.get('code'), str)
                    or not failure['code'] or not isinstance(failure.get('message'), str)):
                self._shutdown()
                raise TargetError('invalid typed target error')
            raise TargetError(failure['message'], code=failure['code'])
        if response.get('status') != 'ok' or not isinstance(response.get('result'), dict):
            self._shutdown()
            raise TargetError('invalid target result')
        result = response['result']
        if operation != 'close' and result.get('snapshot') != self._snapshot:
            self._shutdown()
            raise TargetError('target snapshot changed within a session')
        return result

    def describe(self) -> dict[str, Any]:
        description = self._call('describe', {})
        self._admit('target description', description, 'computwin.target-description.v1')
        self._admit_contract('target description query contract',
                             description.get('query_contract_version'))
        return description

    def verify(self) -> dict[str, Any]:
        """Verify original model and evidence integrity at this boundary."""
        result = self._call('verify', {})
        if result.get('verified') is not True:
            self._shutdown()
            raise TargetError('target did not confirm verification')
        return result

    def brief(self) -> dict[str, Any]:
        """Return grouped modeled hardware and explicit runtime unknowns."""
        brief = self._call('brief', {})
        self._admit('target brief', brief, 'computwin.target-programming-brief.v1')
        return brief

    def guide(self, *, runtime_contract: str | None = None,
              declared_cuts: str | Path | None = None,
              context: dict[str, Any] | None = None) -> dict[str, Any]:
        """Return the session's target programming guide.

        `context` is a `computwin.caller-context.v1` document of runtime facts the caller knows.
        The guide returns it as `caller_context`: supplied by the caller, unverified, with its
        digest, apart from the model facts. A query takes it the same way: `query('inspect',
        entity=..., context=...)`.
        """
        arguments = {} if runtime_contract is None else {'runtime_contract': runtime_contract}
        if context is not None:
            arguments['context'] = context
        if declared_cuts is not None:
            if runtime_contract is None:
                raise ValueError('declared cuts require a runtime contract')
            arguments['declared_cuts'] = str(declared_cuts)
        guide = self._call('guide', arguments)
        self._admit('target guide', guide, 'computwin.target-programming-guide.v1')
        return guide

    def query(self, operation: str, **arguments: Any) -> dict[str, Any]:
        if operation not in ('list', 'inspect', 'connections', 'dependencies', 'validate'):
            raise ValueError(f'unsupported query: {operation}')
        if 'snapshot' in arguments or 'contract_version' in arguments:
            raise ValueError('session supplies snapshot and contract version')
        return self._call(operation, {
            **arguments, 'contract_version': QUERY_CONTRACT_VERSION, 'snapshot': self._snapshot,
        })

    def export(self, kinds: list[str], output: str | Path) -> dict[str, Any]:
        """Write selected details to a durable file and return its receipt."""
        result = self._call('export', {'kinds': kinds, 'output': str(output)})
        receipt = result.get('receipt')
        if not isinstance(receipt, dict):
            self._shutdown()
            raise TargetError('invalid target export receipt')
        self._admit('target export receipt', receipt, 'computwin.target-export-jsonl.v1')
        self._admit_contract('target export receipt query contract',
                             receipt.get('query_contract_version'))
        if (receipt.get('complete') is not True
                or not _export_evidence_ok(receipt.get('evidence'))):
            self._shutdown()
            raise TargetError('invalid target export receipt')
        if receipt.get('snapshot_fingerprint') != self._snapshot.get('fingerprint'):
            self._shutdown()
            raise TargetError('export receipt snapshot does not match session')
        return receipt

    def export_evidence(self, output: str | Path) -> dict[str, Any]:
        """Preserve this session's exact evidence artifact and return its receipt."""
        result = self._call('evidence', {'output': str(output)})
        receipt = result.get('receipt')
        if not isinstance(receipt, dict):
            self._shutdown()
            raise TargetError('invalid target evidence receipt or snapshot')
        self._admit('target evidence receipt', receipt, 'computwin.target-evidence.v1')
        if (receipt.get('complete') is not True
                or receipt.get('snapshot_fingerprint') != self._snapshot.get('fingerprint')):
            self._shutdown()
            raise TargetError('invalid target evidence receipt or snapshot')
        return receipt

    def _admit(self, what: str, document: dict[str, Any], format_id: str) -> None:
        """End the session and raise the common message unless `document` is `format_id` v1."""
        try:
            _admit_document(what, document, format_id)
        except TargetError:
            self._shutdown()
            raise

    def _admit_contract(self, what: str, found: object) -> None:
        """End the session and raise the common message unless the query contract is v1."""
        try:
            _admit_version(what, found, QUERY_CONTRACT_VERSION)
        except TargetError:
            self._shutdown()
            raise

    def _shutdown(self) -> None:
        self._closed = True
        if self.process.poll() is None:
            self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        if self.process.stdin is not None:
            self.process.stdin.close()
        self._reader.join(timeout=5)
        if self.process.stdout is not None and not self._reader.is_alive():
            self.process.stdout.close()

    def close(self) -> None:
        if self._closed:
            return
        try:
            self._call('close', {})
        finally:
            self._shutdown()

    def __enter__(self) -> TargetSession:
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()


def verify_evidence(receipt: dict[str, Any], reference: dict[str, Any],
                    snapshot_fingerprint: str) -> Path:
    """Verify a durable artifact against its snapshot and original reference.

    The file is streamed. A successful return reflects the bytes just read;
    callers must reverify if the file may subsequently change.
    """
    digest_pattern = r'sha256:[0-9a-f]{64}'
    if not isinstance(receipt, dict) or not isinstance(reference, dict):
        raise TargetError('evidence receipt does not match snapshot or source reference')
    _admit_document('target evidence receipt', receipt, 'computwin.target-evidence.v1')
    if (receipt.get('complete') is not True
            or receipt.get('snapshot_fingerprint') != snapshot_fingerprint
            or not isinstance(snapshot_fingerprint, str)
            or re.fullmatch(digest_pattern, snapshot_fingerprint) is None
            or not isinstance(receipt.get('original_uri'), str)
            or not receipt['original_uri']
            or receipt.get('original_uri') != reference.get('uri')
            or receipt.get('sha256') != reference.get('sha256')
            or not isinstance(receipt.get('sha256'), str)
            or re.fullmatch(digest_pattern, receipt['sha256']) is None
            or type(receipt.get('bytes')) is not int or receipt['bytes'] < 0
            or not isinstance(receipt.get('path'), str)):
        raise TargetError('evidence receipt does not match snapshot or source reference')
    selector = reference.get('selector')
    if not isinstance(selector, dict) or not isinstance(selector.get('collection'), str):
        raise TargetError('invalid evidence selector')
    family, _, table = selector['collection'].partition('.')
    index = selector.get('index')
    if not table or not (
        (family == 'materialized' and type(index) is int and index >= 0)
        or (family == 'term' and isinstance(index, str) and isinstance(selector.get('path'), str))
    ):
        raise TargetError('invalid evidence selector')
    path = Path(receipt['path'])
    digest = hashlib.sha256()
    total = 0
    try:
        with path.open('rb') as source:
            while chunk := source.read(65536):
                digest.update(chunk)
                total += len(chunk)
    except OSError as error:
        raise TargetError('evidence file cannot be read') from error
    if total != receipt['bytes'] or 'sha256:' + digest.hexdigest() != receipt['sha256']:
        raise TargetError('evidence file does not match its receipt')
    return path
