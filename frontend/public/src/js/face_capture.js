// Captura facial compartida (checador, login facial y enrolamiento). ADR-0023.
// Requiere face-api.js con tinyFaceDetector, faceLandmark68TinyNet y faceRecognitionNet cargados.
//
// - Calidad: tamaño de la cara, que mire de frente y la luz; si falla, dice qué corregir.
// - Prueba de vida: hay que parpadear (relación de apertura de los ojos con los 68 puntos). Una
//   foto o una pantalla quieta no parpadea. No sustituye un anti-spoofing profesional.
// - Varios cuadros: se envían 3 descriptores tomados justo después del parpadeo y el servidor vota.
(function () {
  'use strict';

  const EYE_L = [36, 37, 38, 39, 40, 41];
  const EYE_R = [42, 43, 44, 45, 46, 47];
  const dist = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  /** Apertura del ojo (EAR): ~0.25–0.35 abierto, cae a la mitad o menos al cerrarlo. */
  function eyeRatio(points, idx) {
    const p = idx.map((i) => points[i]);
    return (dist(p[1], p[5]) + dist(p[2], p[4])) / (2 * (dist(p[0], p[3]) || 1));
  }
  function eyesOpen(landmarks) {
    const pts = landmarks.positions;
    return (eyeRatio(pts, EYE_L) + eyeRatio(pts, EYE_R)) / 2;
  }
  /** Giro horizontal aproximado: posición de la nariz entre las comisuras de los ojos (0 = de frente). */
  function yaw(landmarks) {
    const p = landmarks.positions;
    const l = p[36], r = p[45];
    return (p[30].x - (l.x + r.x) / 2) / (Math.abs(r.x - l.x) || 1);
  }

  const probe = document.createElement('canvas');
  probe.width = probe.height = 24;
  /** Luminancia media (0–255) de la zona de la cara. */
  function brightness(video, box) {
    try {
      const ctx = probe.getContext('2d', { willReadFrequently: true });
      ctx.drawImage(video, box.x, box.y, box.width, box.height, 0, 0, 24, 24);
      const d = ctx.getImageData(0, 0, 24, 24).data;
      let sum = 0;
      for (let i = 0; i < d.length; i += 4) sum += 0.299 * d[i] + 0.587 * d[i + 1] + 0.114 * d[i + 2];
      return sum / (d.length / 4);
    } catch {
      return 128; // si no se puede medir, no se bloquea
    }
  }

  /** ¿El cuadro sirve? Devuelve null si sí, o el mensaje de qué corregir. */
  function qualityIssue(det, video, maxYaw = 0.16) {
    const box = det.detection.box;
    const vw = video.videoWidth || 640;
    if (det.detection.score < 0.6) return 'Mira de frente a la cámara';
    if (box.width < vw * 0.2) return 'Acércate un poco a la cámara';
    if (box.width > vw * 0.85) return 'Aléjate un poco de la cámara';
    if (Math.abs(yaw(det.landmarks)) > maxYaw) return 'Mira de frente a la cámara';
    const lum = brightness(video, box);
    if (lum < 55) return 'Hay poca luz: busca un lugar más iluminado';
    if (lum > 220) return 'Demasiada luz de frente: muévete un poco';
    return null;
  }

  /**
   * Detecta un parpadeo comparando contra la apertura habitual de los ojos de la persona
   * (umbral relativo: funciona aunque los 68 puntos del modelo "tiny" sean algo ruidosos).
   */
  class BlinkTracker {
    constructor() { this.base = null; this.closed = false; this.blinked = false; }
    push(ratio) {
      if (this.base === null) { this.base = ratio; return false; }
      if (!this.closed && ratio > this.base * 0.9) this.base = this.base * 0.8 + ratio * 0.2;
      if (ratio < this.base * 0.72) this.closed = true;
      else if (this.closed && ratio > this.base * 0.85) { this.blinked = true; this.closed = false; }
      return this.blinked;
    }
  }

  function tinyOpts() {
    return new faceapi.TinyFaceDetectorOptions({ inputSize: 224, scoreThreshold: 0.5 });
  }

  /**
   * Identificación (checador / login): calidad → parpadeo → N descriptores con ojos abiertos.
   * @returns {Promise<number[][]>}
   */
  async function capture(video, { frames = 3, liveness = true, timeoutMs = 15000, onStatus = () => {}, onDetection = () => {}, shouldStop = () => false } = {}) {
    const opts = tinyOpts();
    const end = Date.now() + timeoutMs;
    const blink = new BlinkTracker();
    let live = !liveness;
    const out = [];
    while (Date.now() < end) {
      if (shouldStop()) throw new Error('Cámara detenida.');
      // Antes del parpadeo solo puntos de la cara (más rápido, para no perder el parpadeo).
      const det = live
        ? await faceapi.detectSingleFace(video, opts).withFaceLandmarks(true).withFaceDescriptor()
        : await faceapi.detectSingleFace(video, opts).withFaceLandmarks(true);
      if (!det) { onStatus('Buscando rostro...', ''); out.length = 0; await sleep(80); continue; }
      onDetection(det);
      const issue = qualityIssue(det, video);
      if (issue) { onStatus(issue, 'warning'); await sleep(80); continue; }
      const ratio = eyesOpen(det.landmarks);
      if (!live) {
        live = blink.push(ratio);
        onStatus(live ? 'Listo, no te muevas...' : 'Parpadea para confirmar que eres tú', live ? 'success' : '');
        continue;
      }
      if (blink.base !== null && ratio < blink.base * 0.85) continue; // ojos cerrados: no sirve
      out.push(Array.from(det.descriptor));
      onStatus('Verificando...', 'success');
      if (out.length >= frames) return out;
      await sleep(120);
    }
    throw new Error(liveness && !live
      ? 'No se detectó el parpadeo. Intenta de nuevo o usa tu usuario y contraseña.'
      : 'No se pudo capturar tu rostro. Intenta de nuevo con mejor luz.');
  }

  const ENROLL_STEPS = [
    'Mira de frente a la cámara',
    'Gira la cabeza un poco a tu izquierda',
    'Gira la cabeza un poco a tu derecha',
    'Levanta un poco la barbilla',
    'Vuelve a mirar de frente',
  ];

  /**
   * Enrolamiento: 5 muestras con ángulos ligeramente distintos (el gerente está presente, sin
   * prueba de vida). Las muestras deben ser de la misma persona: el servidor lo verifica.
   * @returns {Promise<number[][]>}
   */
  async function captureSamples(video, { onStatus = () => {}, onDetection = () => {}, shouldStop = () => false, timeoutMs = 45000 } = {}) {
    const opts = tinyOpts();
    const end = Date.now() + timeoutMs;
    const out = [];
    for (let i = 0; i < ENROLL_STEPS.length; i++) {
      const step = `${ENROLL_STEPS[i]} (${i + 1}/${ENROLL_STEPS.length})`;
      onStatus(step, '');
      await sleep(i === 0 ? 300 : 1100); // tiempo para moverse
      let got = false;
      while (!got) {
        if (shouldStop()) throw new Error('Captura cancelada.');
        if (Date.now() > end) throw new Error('Se agotó el tiempo. Intenta de nuevo con mejor luz.');
        const det = await faceapi.detectSingleFace(video, opts).withFaceLandmarks(true).withFaceDescriptor();
        if (!det) { onStatus(`${step}: no veo tu rostro`, 'warning'); await sleep(120); continue; }
        onDetection(det);
        const issue = qualityIssue(det, video, 0.35);
        if (issue) { onStatus(`${step}: ${issue.toLowerCase()}`, 'warning'); await sleep(120); continue; }
        out.push(Array.from(det.descriptor));
        got = true;
      }
    }
    return out;
  }

  window.KLFace = { capture, captureSamples, qualityIssue, BlinkTracker, eyesOpen, yaw };
})();
