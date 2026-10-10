(() => {
  const panel = document.getElementById('schema-rpc-stream');
  if (!panel) return;

  const target = document.getElementById('schema-rpc-stream-target');
  const method = document.getElementById('schema-rpc-stream-method');
  const descriptor = document.getElementById('schema-rpc-stream-descriptor');
  const request = document.getElementById('schema-rpc-stream-json');
  const token = document.getElementById('schema-rpc-stream-token');
  const start = document.getElementById('schema-rpc-stream-start');
  const cancel = document.getElementById('schema-rpc-stream-cancel');
  const status = document.getElementById('schema-rpc-stream-status');
  const events = document.getElementById('schema-rpc-stream-events');
  if (!target || !method || !descriptor || !request || !token || !start || !cancel || !status || !events) return;

  const chinese = panel.dataset.language === 'zh';
  const text = (zh, en) => chinese ? zh : en;
  const state = { controller: null, messageCount: 0, terminal: false, manuallyCancelled: false };

  const setStatus = (value, isError = false) => {
    status.textContent = value;
    status.classList.toggle('copy-status-error', isError);
    status.classList.toggle('copy-status-ok', !isError && state.terminal);
  };

  const setControls = (streaming) => {
    const targetHasChoices = target.options.length > 1;
    const methodHasChoices = [...method.options].some((option) => option.dataset.methodName);
    target.disabled = streaming || !targetHasChoices;
    method.disabled = streaming || !methodHasChoices || !target.value;
    request.disabled = streaming;
    token.disabled = streaming;
    cancel.disabled = !streaming;
    start.disabled = streaming || !target.value || !method.value || !methodHasChoices;
  };

  const filterMethods = () => {
    for (const option of method.options) {
      if (!option.dataset.methodName) continue;
      option.hidden = option.dataset.targetId !== target.value;
      option.disabled = option.hidden;
    }
    method.value = '';
    setControls(Boolean(state.controller));
  };

  const appendMessage = (event) => {
    const item = document.createElement('article');
    item.className = 'rpc-stream-item';
    const heading = document.createElement('div');
    heading.className = 'rpc-stream-item-head';
    const sequence = document.createElement('strong');
    sequence.textContent = text(`消息 ${event.sequence}`, `Message ${event.sequence}`);
    const size = document.createElement('span');
    size.textContent = text(`${event.messageBytes} 字节 · 累计 ${event.totalBytes}`, `${event.messageBytes} bytes · ${event.totalBytes} total`);
    heading.append(sequence, size);
    const message = document.createElement('pre');
    message.textContent = event.messageJson;
    item.append(heading, message);
    events.appendChild(item);
    state.messageCount = event.sequence;
    if (events.children.length > 100) events.firstElementChild?.remove();
    events.scrollTop = events.scrollHeight;
  };

  const appendTerminal = (message, isError) => {
    const item = document.createElement('div');
    item.className = `rpc-stream-terminal${isError ? ' is-error' : ''}`;
    item.textContent = message;
    events.appendChild(item);
    events.scrollTop = events.scrollHeight;
  };

  const handleEvent = (event) => {
    if (event.type === 'started') {
      setStatus(text('已连接，等待响应…', 'Connected; waiting for responses…'));
      return;
    }
    if (event.type === 'message') {
      appendMessage(event);
      setStatus(text(`已收到 ${state.messageCount} 条消息`, `Received ${state.messageCount} messages`));
      return;
    }
    if (event.type === 'complete') {
      state.terminal = true;
      const summary = text(
        `正常结束 · gRPC ${event.grpcCode} · ${event.messageCount} 条消息 · ${event.responseBytes} 字节 · ${event.trailerCount} 个 trailer（值已隐藏）`,
        `Completed · gRPC ${event.grpcCode} · ${event.messageCount} messages · ${event.responseBytes} bytes · ${event.trailerCount} trailers (values hidden)`,
      );
      setStatus(summary);
      appendTerminal(summary, false);
      if (event.trailerNames?.length) {
        const names = event.trailerNames.join(', ');
        appendTerminal(text(`Trailer 名称：${names}（值已隐藏）`, `Trailer keys: ${names} (values hidden)`), false);
      }
      return;
    }
    if (event.type === 'error') {
      state.terminal = true;
      const reason = streamErrorText(event.reason);
      const statusCode = event.grpcCode ? ` · gRPC ${event.grpcCode}` : '';
      const summary = text(
        `流不完整：${reason}${statusCode} · 已收到 ${event.messageCount} 条`,
        `Partial stream: ${reason}${statusCode} · ${event.messageCount} messages received`,
      );
      setStatus(summary, true);
      appendTerminal(summary, true);
    }
  };

  const streamErrorText = (reason) => {
    const labels = {
      'duration-limit': ['达到流持续时间上限', 'Stream duration limit reached'],
      'message-size-limit': ['单条响应超过大小上限', 'A response message exceeded its size limit'],
      'stream-size-limit': ['累计响应超过大小上限', 'The cumulative response exceeded its size limit'],
      'rendered-size-limit': ['展示结果超过大小上限', 'Rendered output exceeded its size limit'],
      'message-rate-limit': ['响应速率超过上限', 'Response message rate exceeded its limit'],
      'message-count-limit': ['响应消息数量超过上限', 'Response message count exceeded its limit'],
      'response-decode': ['响应无法按 Schema 解码', 'Response could not be decoded with the schema'],
      'response-format': ['响应无法转换为 JSON', 'Response could not be formatted as JSON'],
      'remote-status': ['远端返回非成功 gRPC 状态', 'Remote service returned a non-OK gRPC status'],
    };
    const label = labels[reason] || ['流处理失败', 'The stream failed'];
    return text(label[0], label[1]);
  };

  const consumeSse = async (response, controller) => {
    if (!response.body) throw new Error(text('浏览器不支持流式响应。', 'Streaming responses are unavailable in this browser.'));
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    while (true) {
      const { done, value } = await reader.read();
      buffer += decoder.decode(value || new Uint8Array(), { stream: !done });
      let boundary = buffer.indexOf('\n\n');
      while (boundary >= 0) {
        const frame = buffer.slice(0, boundary);
        buffer = buffer.slice(boundary + 2);
        const data = frame.split(/\r?\n/).find((line) => line.startsWith('data:'));
        if (data) handleEvent(JSON.parse(data.slice(5).trim()));
        boundary = buffer.indexOf('\n\n');
      }
      if (done) break;
      if (controller.signal.aborted) return;
    }
    if (!state.terminal && !controller.signal.aborted) {
      const message = text(
        `连接在最终状态前结束；已有 ${state.messageCount} 条消息，结果不完整。`,
        `Connection ended before final status; ${state.messageCount} messages are partial.`,
      );
      state.terminal = true;
      setStatus(message, true);
      appendTerminal(message, true);
    }
  };

  const startStream = async () => {
    if (start.disabled || state.controller) return;
    const selectedMethod = method.selectedOptions[0];
    if (!selectedMethod?.dataset.methodName) return;

    events.replaceChildren();
    state.messageCount = 0;
    state.terminal = false;
    state.manuallyCancelled = false;
    const controller = new AbortController();
    state.controller = controller;
    const bearerToken = token.value;
    token.value = '';
    setControls(true);
    setStatus(text('正在连接受控测试服务…', 'Connecting to the allowlisted test service…'));

    try {
      const streamUrl = `/_grpc_toolset/rpc-stream?lang=${encodeURIComponent(panel.dataset.language || 'zh')}`;
      const response = await fetch(streamUrl, {
        method: 'POST',
        headers: {
          Accept: 'text/event-stream',
          'Content-Type': 'application/json',
        },
        cache: 'no-store',
        credentials: 'same-origin',
        body: JSON.stringify({
          targetId: target.value,
          methodFullName: selectedMethod.dataset.methodName,
          descriptorSetBase64: descriptor.value,
          json: request.value,
          bearerToken,
        }),
        signal: controller.signal,
      });
      if (!response.ok) {
        let detail = '';
        try {
          const payload = await response.json();
          detail = payload.error || '';
          if (payload.grpcCode) detail += ` · gRPC ${payload.grpcCode}`;
        } catch (_) {}
        throw new Error(detail || text(`请求失败（HTTP ${response.status}）`, `Request failed (HTTP ${response.status})`));
      }
      await consumeSse(response, controller);
    } catch (error) {
      if (!controller.signal.aborted) {
        const message = error instanceof Error
          ? error.message
          : text('流连接失败。', 'The stream connection failed.');
        setStatus(message, true);
        appendTerminal(message, true);
      } else if (state.manuallyCancelled) {
        const message = text(
          `已取消；保留 ${state.messageCount} 条部分结果。`,
          `Cancelled; kept ${state.messageCount} partial messages.`,
        );
        state.terminal = true;
        setStatus(message);
        appendTerminal(message, false);
      }
    } finally {
      if (state.controller === controller) state.controller = null;
      setControls(false);
    }
  };

  const cancelStream = () => {
    if (!state.controller) return;
    state.manuallyCancelled = true;
    state.controller.abort();
    cancel.disabled = true;
  };

  target.addEventListener('change', filterMethods);
  method.addEventListener('change', () => setControls(Boolean(state.controller)));
  start.addEventListener('click', () => void startStream());
  cancel.addEventListener('click', cancelStream);
  window.addEventListener('pagehide', () => state.controller?.abort(), { once: true });
  filterMethods();
})();