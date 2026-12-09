import http from 'k6/http';
import { sleep } from 'k6';
import { Trend } from 'k6/metrics';

const latency = new Trend('cold_burst_ms', true);
const base = (__ENV.BASE_URL || '').replace(/\/$/, '');
const path = __ENV.PATH || '/v1/orders/tables';
export const options = { scenarios: { burst: { executor: 'per-vu-iterations',
  vus: Number(__ENV.BURST_VUS || 20), iterations: Number(__ENV.BURSTS || 3), maxDuration: '20m' } } };
export default function () {
  if (!base) throw new Error('BASE_URL requerido');
  if (__ITER > 0) sleep(Number(__ENV.IDLE_SECONDS || 180));
  const r = http.get(base + path, { headers: { Authorization: `Bearer ${__ENV.ID_TOKEN || ''}` },
    tags: { burst: String(__ITER + 1) } });
  latency.add(r.timings.duration, { burst: String(__ITER + 1) });
}
