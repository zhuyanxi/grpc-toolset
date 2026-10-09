(() => {
  const mode = document.getElementById('wire-processing-mode');
  if (!mode) return;

  const serverWorkflow = document.getElementById('wire-server-workflow');
  const localPanel = document.getElementById('wire-local-workflow');
  const localResult = document.getElementById('wire-local-result-content');
  const modeNote = document.getElementById('wire-processing-mode-note');
  const localAvailable = mode.dataset.localAvailable === 'true';
  let worker = null;
  let workerUrl = null;
  let timer = 0;
  let hasLocalResult = false;

  const isEnglish = document.documentElement.lang.toLowerCase().startsWith('en');
  const text = (chinese, english) => isEnglish ? english : chinese;

  const clearWorker = () => {
    if (timer) window.clearTimeout(timer);
    timer = 0;
    if (worker) worker.terminate();
    worker = null;
    if (workerUrl) URL.revokeObjectURL(workerUrl);
    workerUrl = null;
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

    for (const frame of result.frames) {
      const block = document.createElement('section');
      block.className = 'frame-block';
      const heading = document.createElement('div');
      heading.className = 'frame-head';
      appendText(heading, 'span', `${text('帧', 'Frame')} #${frame.index}`);
      appendText(heading, 'span', `${text('偏移', 'Offset')} 0x${Number(frame.offset).toString(16)}`);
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

        const request = event.data;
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

  const runLocal = (event) => {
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
    timer = window.setTimeout(() => {
      clearWorker();
      showError(text('本地解析超过 750 ms 限额，已停止；请缩小输入或显式切换服务端模式。', 'Local parsing exceeded the 750 ms limit and was stopped. Reduce the input or explicitly switch to Server mode.'));
    }, 750);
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
      input: document.getElementById('wire-local-input').value,
      encoding: document.getElementById('wire-local-encoding').value,
      framing: document.getElementById('wire-local-framing').value,
      language: isEnglish ? 'en' : 'zh',
      wasmUrl: new URL('/_grpc_toolset/local-wire.wasm', window.location.href).href,
    });
  };

  mode.addEventListener('change', updateMode);
  document.addEventListener('input', (event) => {
    const target = event.target;
    if (target && target.id === 'wire-local-input') markStale();
  });
  document.addEventListener('change', (event) => {
    const target = event.target;
    if (target && ['wire-local-encoding', 'wire-local-framing'].includes(target.id)) markStale();
  });
  document.addEventListener('click', (event) => {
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
})();