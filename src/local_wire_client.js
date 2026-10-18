(() => {
  const mode = document.getElementById('wire-processing-mode');
  if (!mode) return;

  const serverWorkflow = document.getElementById('wire-server-workflow');
  const localPanel = document.getElementById('wire-local-workflow');
  const localResult = document.getElementById('wire-local-result-content');
  const modeNote = document.getElementById('wire-processing-mode-note');
  const captureInput = document.getElementById('wire-local-capture-file');
  const captureStatus = document.getElementById('wire-local-capture-status');
  const captureSubmit = document.getElementById('wire-local-pcap-submit');
  const cancelButton = document.getElementById('wire-local-cancel');
  const localSubmit = document.getElementById('wire-local-submit');
  const grpcPorts = document.getElementById('wire-local-grpc-ports');
  const localAvailable = mode.dataset.localAvailable === 'true';
  const MAX_CAPTURE_BYTES = 8 * 1024 * 1024;
  let worker = null;
  let workerUrl = null;
  let timer = 0;
  let hasLocalResult = false;

  const isEnglish = document.documentElement.lang.toLowerCase().startsWith('en');
  const text = (chinese, english) => isEnglish ? english : chinese;
  const formatTimestamp = (value) => {
    if (value == null || !Number.isFinite(Number(value))) return null;
    const timestamp = Number(value);
    const absolute = Math.abs(timestamp);
    const seconds = Math.floor(absolute / 1_000_000);
    const micros = String(absolute % 1_000_000).padStart(6, '0');
    return `${timestamp < 0 ? '-' : ''}${seconds}.${micros}s`;
  };

  const setBusy = (busy) => {
    if (localSubmit) localSubmit.disabled = busy;
    if (cancelButton) cancelButton.disabled = !busy;
    if (captureSubmit) {
      const file = captureInput?.files?.[0];
      captureSubmit.disabled = busy || !file || file.size > MAX_CAPTURE_BYTES;
    }
  };

  const updateCaptureSelection = () => {
    const file = captureInput?.files?.[0];
    if (!file) {
      captureStatus.textContent = text(
        '最多 8 MiB；选择文件不会读取内容。',
        'Maximum 8 MiB; selecting a file does not read its contents.',
      );
    } else if (file.size > MAX_CAPTURE_BYTES) {
      captureStatus.textContent = text(
        '文件超过 8 MiB 上限；尚未读取文件内容。',
        'File exceeds the 8 MiB limit; its contents have not been read.',
      );
    } else {
      captureStatus.textContent = text(
        `已选择 ${file.size} 字节；点击分析后才会在 Worker 中读取。`,
        `${file.size} bytes selected; the worker reads it only after Analyze.`,
      );
    }
    setBusy(Boolean(worker));
  };

  const clearWorker = () => {
    if (timer) window.clearTimeout(timer);
    timer = 0;
    if (worker) worker.terminate();
    worker = null;
    if (workerUrl) URL.revokeObjectURL(workerUrl);
    workerUrl = null;
    setBusy(false);
  };

  const appendText = (parent, tag, value, className) => {
    const element = document.createElement(tag);
    if (className) element.className = className;
    element.textContent = value == null ? '' : String(value);
    parent.appendChild(element);
    return element;
  };

  const showError = (message) => {
    localResult.replaceChildren();
    const error = appendText(localResult, 'div', message, 'actionable-error banner banner-err');
    error.setAttribute('role', 'alert');
    error.setAttribute('aria-live', 'assertive');
    hasLocalResult = true;
  };

  const render = (result) => {
    localResult.replaceChildren();
    if (result.error) {
      showError(result.error);
      return;
    }

    const status = appendText(
      localResult,
      'div',
      result.complete
        ? text('本地解析完成', 'Local decode complete')
        : text('本地解析不完整', 'Local decode incomplete'),
      `result-state ${result.complete ? 'result-state-ok' : 'metadata-state-limited'}`,
    );
    status.setAttribute('role', 'status');

    const fields = result.frames.flatMap((frame) => frame.rows || []);
    const summaryItems = [
      [text('处理模式', 'Processing mode'), text('浏览器本地', 'Browser local')],
      [text('输入字节', 'Input bytes'), result.inputBytes],
      [text('分帧', 'Framing'), result.framed ? text('gRPC 帧', 'gRPC frames') : text('裸消息', 'Raw message')],
      [text('字段数', 'Fields'), fields.length],
    ];
    if (result.capture) {
      summaryItems.push(
        [text('抓包格式', 'Capture format'), result.capture.format],
        [text('处理包数', 'Packets processed'), result.capture.packetsProcessed],
        [text('HTTP/2 DATA 帧', 'HTTP/2 DATA frames'), result.capture.http2DataFrames],
        [text('gRPC 消息', 'gRPC messages'), result.capture.grpcMessages],
      );
    }
    const summary = document.createElement('dl');
    summary.className = 'kv';
    for (const [label, value] of summaryItems) {
      const item = document.createElement('div');
      appendText(item, 'dt', label);
      appendText(item, 'dd', value);
      summary.appendChild(item);
    }
    localResult.appendChild(summary);

    if (result.limit) {
      const notice = appendText(localResult, 'div', '', 'banner banner-info');
      notice.setAttribute('role', 'status');
      appendText(notice, 'div', text('本地结果已受限', 'Local result limited'), 'banner-title');
      appendText(notice, 'div', result.limit);
    }

    if (result.capture?.issue) {
      const notice = appendText(localResult, 'div', '', 'banner banner-info');
      notice.setAttribute('role', 'status');
      appendText(notice, 'div', text('抓包结果为部分结果', 'Partial capture result'), 'banner-title');
      appendText(notice, 'div', result.capture.issue);
    }
    for (const flow of [...(result.capture?.flowIssues || []), ...(result.capture?.tlsFlows || [])]) {
      const notice = appendText(localResult, 'div', '', 'banner banner-info');
      notice.setAttribute('role', 'status');
      appendText(notice, 'div', `TCP stream #${flow.tcpStreamId} · ${flow.direction}`, 'banner-title');
      appendText(notice, 'div', flow.issue);
    }

    if (result.capture && result.frames.length === 0) {
      appendText(
        localResult,
        'div',
        text('没有找到可展示的明文 gRPC 消息。', 'No displayable cleartext gRPC messages were found.'),
        'empty',
      );
    }

    for (const frame of result.frames) {
      const block = document.createElement('section');
      block.className = 'frame-block';
      const heading = document.createElement('div');
      heading.className = 'frame-head';
      appendText(heading, 'span', `${text('帧', 'Frame')} #${frame.index}`);
      if (frame.source) {
        appendText(heading, 'span', `TCP stream #${frame.source.tcpStreamId}`);
        appendText(heading, 'span', frame.source.direction);
        appendText(heading, 'span', `HTTP/2 stream #${frame.source.http2StreamId}`);
        appendText(
          heading,
          'span',
          `${text('包', 'Packets')} #${frame.source.packetStart + 1}-#${frame.source.packetEnd + 1}`,
        );
        const startTime = formatTimestamp(frame.source.timestampStartUs);
        const endTime = formatTimestamp(frame.source.timestampEndUs);
        if (startTime || endTime) {
          appendText(
            heading,
            'span',
            `${text('时间', 'Time')} ${startTime || '?'} - ${endTime || '?'}`,
          );
        }
        appendText(
          heading,
          'span',
          `${text('TCP 流偏移', 'TCP stream offset')} 0x${Number(frame.source.tcpStreamOffset).toString(16)}`,
        );
        if (frame.source.captureFileOffset != null) {
          appendText(
            heading,
            'span',
            `${text('抓包字节偏移', 'Capture byte offset')} 0x${Number(frame.source.captureFileOffset).toString(16)}`,
          );
        }
      } else {
        appendText(heading, 'span', `${text('偏移', 'Offset')} 0x${Number(frame.offset).toString(16)}`);
      }
      if (frame.compressed) {
        appendText(heading, 'span', text('已压缩', 'compressed'), 'badge badge-warn');
      }
      block.appendChild(heading);

      if (frame.issue) {
        const issue = appendText(block, 'div', frame.issue, 'actionable-error banner banner-err');
        issue.setAttribute('role', 'alert');
      }
      if (!frame.rows || frame.rows.length === 0) {
        appendText(
          block,
          'div',
          text('该帧没有可展示的完整字段', 'This frame has no complete fields to display'),
          'empty',
        );
      } else {
        const wrap = document.createElement('div');
        wrap.className = 'table-wrap';
        const table = document.createElement('table');
        table.className = 'ftable';
        const head = document.createElement('thead');
        const headRow = document.createElement('tr');
        for (const label of [
          text('路径', 'Path'),
          text('线类型', 'Wire type'),
          text('类型', 'Kind'),
          text('候选解释', 'Candidate readings'),
          text('原始字节', 'Raw bytes'),
          text('帧内偏移', 'Frame offset'),
        ]) appendText(headRow, 'th', label);
        head.appendChild(headRow);
        table.appendChild(head);

        const body = document.createElement('tbody');
        for (const row of frame.rows) {
          const tr = document.createElement('tr');
          appendText(tr, 'td', row.path, `path d${Math.min(row.depth, 4)}`);
          appendText(tr, 'td', row.wire, 'wire');
          appendText(tr, 'td', row.kind, 'kind');
          const value = document.createElement('td');
          value.className = 'val';
          appendText(value, 'div', row.value);
          const chips = document.createElement('div');
          chips.className = 'chips';
          for (const reading of row.readings || []) {
            const chip = document.createElement('span');
            chip.className = `chip${reading.primary ? ' is-primary' : ''}`;
            appendText(chip, 'b', reading.label);
            chip.appendChild(document.createTextNode(` ${reading.value}`));
            chips.appendChild(chip);
          }
          value.appendChild(chips);
          tr.appendChild(value);
          appendText(tr, 'td', row.hex, 'raw');
          appendText(tr, 'td', `0x${Number(row.offset).toString(16)}`, 'raw');
          body.appendChild(tr);
        }
        table.appendChild(body);
        wrap.appendChild(table);
        block.appendChild(wrap);
      }
      localResult.appendChild(block);
    }
    hasLocalResult = true;
  };

  const workerSource = `
    self.onmessage = async (event) => {
      let wasm;
      let inputPointer = 0;
      let inputLength = 0;
      let outputPointer = 0;
      let outputLength = 0;
      try {
        const response = await fetch(event.data.wasmUrl, {
          cache: 'force-cache',
          credentials: 'same-origin'
        });
        if (!response.ok) throw new Error('Local parser is unavailable in this build.');
        const compiled = await WebAssembly.instantiate(await response.arrayBuffer());
        wasm = compiled.instance.exports;
        if (!wasm.local_wire_process || !wasm.memory) throw new Error('Local parser could not initialize.');

        let request = event.data;
        if (event.data.captureFile) {
          const file = event.data.captureFile;
          if (file.size > 8 * 1024 * 1024) throw new Error('Capture exceeds local size limit.');
          const bytes = new Uint8Array(await file.arrayBuffer());
          const chunks = [];
          for (let offset = 0; offset < bytes.length; offset += 0x8000) {
            chunks.push(String.fromCharCode(...bytes.subarray(offset, offset + 0x8000)));
          }
          request = {
            input: '',
            encoding: 'auto',
            framing: 'auto',
            language: event.data.language,
            captureBase64: btoa(chunks.join('')),
            grpcPorts: event.data.grpcPorts,
          };
        }
        const encoded = new TextEncoder().encode(JSON.stringify(request));
        inputLength = encoded.length;
        inputPointer = wasm.local_wire_alloc(inputLength);
        new Uint8Array(wasm.memory.buffer, inputPointer, inputLength).set(encoded);

        const packed = wasm.local_wire_process(inputPointer, inputLength);
        wasm.local_wire_dealloc(inputPointer, inputLength);
        inputPointer = 0;
        outputPointer = Number(packed >> 32n);
        outputLength = Number(packed & 0xffffffffn);
        if (!outputPointer || outputLength === 0) throw new Error('Local parser returned no result.');
        const encodedOutput = new Uint8Array(wasm.memory.buffer, outputPointer, outputLength);
        const result = JSON.parse(new TextDecoder().decode(encodedOutput));
        wasm.local_wire_dealloc(outputPointer, outputLength);
        outputPointer = 0;
        self.postMessage({ ok: true, result });
      } catch (_) {
        if (wasm && inputPointer) wasm.local_wire_dealloc(inputPointer, inputLength);
        if (wasm && outputPointer) wasm.local_wire_dealloc(outputPointer, outputLength);
        self.postMessage({ ok: false });
      }
    };
  `;

  const updateMode = () => {
    const local = mode.value === 'local';
    const unavailable = local && !localAvailable;
    serverWorkflow.hidden = local;
    localPanel.hidden = !local;
    modeNote.textContent = unavailable
      ? modeNote.dataset.unavailableText
      : local ? modeNote.dataset.localText : modeNote.dataset.serverText;
    if (!local) clearWorker();
  };

  const markStale = () => {
    if (worker) {
      clearWorker();
      showError(text(
        '输入或选项在解析期间更改；本次本地任务已取消，请重新提交。',
        'Input or options changed during parsing; the local task was canceled. Submit again to rerun.',
      ));
      return;
    }
    if (!hasLocalResult) return;
    const status = localResult.querySelector('.result-state');
    if (!status) return;
    status.className = 'result-state metadata-state-warning';
    status.textContent = text('输入或选项已更改；请重新运行本地解析。', 'Input or options changed; run local decoding again.');
  };

  const runLocal = (event, requestOverride = null, timeoutMs = 750) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    clearWorker();
    hasLocalResult = false;
    localResult.replaceChildren();

    if (!localAvailable) {
      showError(modeNote.dataset.unavailableText);
      return;
    }
    if (typeof Worker !== 'function' || typeof WebAssembly !== 'object') {
      showError(text('当前浏览器不支持本地 WASM 解析；切换到服务端模式需显式提交。', 'This browser cannot run local WASM parsing. Select Server mode and submit explicitly to use server processing.'));
      return;
    }

    appendText(localResult, 'div', text('正在浏览器本地解析…', 'Decoding locally in your browser…'), 'result-state');
    try {
      workerUrl = URL.createObjectURL(new Blob([workerSource], { type: 'text/javascript' }));
      worker = new Worker(workerUrl);
    } catch (_) {
      clearWorker();
      showError(text('无法启动本地 Worker；未向服务端回退。', 'Could not start the local worker; no server fallback was attempted.'));
      return;
    }
    setBusy(true);
    timer = window.setTimeout(() => {
      clearWorker();
      showError(requestOverride?.captureFile
        ? text('抓包分析超过 5 秒限额，已停止；可缩小文件或检查更少的端口。', 'Capture analysis exceeded the 5 second limit and was stopped. Reduce the file or inspect fewer ports.')
        : text('本地解析超过 750 ms 限额，已停止；请缩小输入或显式切换服务端模式。', 'Local parsing exceeded the 750 ms limit and was stopped. Reduce the input or explicitly switch to Server mode.'));
    }, timeoutMs);
    worker.onmessage = (message) => {
      clearWorker();
      if (!message.data || !message.data.ok) {
        showError(text('本地解析器无法初始化；如需服务端处理，请显式切换模式。', 'The local parser could not initialize. Explicitly switch modes to request server processing.'));
        return;
      }
      render(message.data.result);
    };
    worker.onerror = () => {
      clearWorker();
      showError(text('本地解析器运行失败；未向服务端回退。', 'Local parser failed; no server fallback was attempted.'));
    };

    worker.postMessage({
      ...(requestOverride || {
        input: document.getElementById('wire-local-input').value,
        encoding: document.getElementById('wire-local-encoding').value,
        framing: document.getElementById('wire-local-framing').value,
      }),
      language: isEnglish ? 'en' : 'zh',
      wasmUrl: new URL('/_grpc_toolset/local-wire.wasm', window.location.href).href,
    });
  };

  const runCapture = (event) => {
    const file = captureInput?.files?.[0];
    if (!file) {
      event.preventDefault();
      event.stopImmediatePropagation();
      showError(text('请先选择 PCAP 或 PCAPNG 文件。', 'Select a PCAP or PCAPNG file first.'));
      return;
    }
    if (file.size > MAX_CAPTURE_BYTES) {
      event.preventDefault();
      event.stopImmediatePropagation();
      showError(text('文件超过 8 MiB 的本地处理上限。', 'The file exceeds the 8 MiB local-processing limit.'));
      return;
    }
    runLocal(event, {
      captureFile: file,
      grpcPorts: grpcPorts.value,
    }, 5000);
  };

  const cancelLocal = (event) => {
    if (!worker) return;
    event.preventDefault();
    clearWorker();
    showError(text('本地任务已取消；没有保留部分输出。', 'The local task was canceled; no partial output was retained.'));
  };

  mode.addEventListener('change', updateMode);
  document.addEventListener('input', (event) => {
    const target = event.target;
    if (target && ['wire-local-input', 'wire-local-grpc-ports'].includes(target.id)) markStale();
  });
  document.addEventListener('change', (event) => {
    const target = event.target;
    if (target && target.id === 'wire-local-capture-file') {
      updateCaptureSelection();
      markStale();
    }
    if (target && ['wire-local-encoding', 'wire-local-framing', 'wire-local-grpc-ports'].includes(target.id)) markStale();
  });
  document.addEventListener('click', (event) => {
    const captureButton = event.target instanceof Element
      ? event.target.closest('#wire-local-pcap-submit')
      : null;
    if (captureButton && mode.value === 'local') {
      runCapture(event);
      return;
    }
    const cancel = event.target instanceof Element
      ? event.target.closest('#wire-local-cancel')
      : null;
    if (cancel) {
      cancelLocal(event);
      return;
    }
    const target = event.target instanceof Element ? event.target.closest('#wire-local-submit') : null;
    if (target && mode.value === 'local') {
      runLocal(event);
      return;
    }
    const copyButton = event.target instanceof Element
      ? event.target.closest('#wire-local-copy-draft')
      : null;
    if (copyButton) {
      event.preventDefault();
      const serverInput = document.getElementById('wire-input');
      const localInput = document.getElementById('wire-local-input');
      const status = document.getElementById('wire-local-copy-status');
      localInput.value = serverInput.value;
      status.textContent = text('草稿已在浏览器内复制到本地输入。', 'Draft copied locally in this browser.');
      markStale();
    }
  }, true);
  updateMode();
  updateCaptureSelection();
})();