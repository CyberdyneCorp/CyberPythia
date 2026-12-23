<script lang="ts">
  /** One value over time, with a crosshair and the same numbers as a table. */
  import type { TrendPoint } from '$lib/models';

  let { points }: { points: TrendPoint[] } = $props();

  const HEIGHT = 150;
  const PAD = { top: 12, right: 34, bottom: 22, left: 34 };
  let width = $state(600);
  let at = $state<number | null>(null);

  const top = $derived(niceTop(Math.max(...points.map((p) => p.open_issues), 1)));
  const x = (i: number) => PAD.left + (i / Math.max(points.length - 1, 1)) * (width - PAD.left - PAD.right);
  const y = (v: number) => PAD.top + (1 - v / top) * (HEIGHT - PAD.top - PAD.bottom);
  const line = $derived(points.map((p, i) => `${x(i)},${y(p.open_issues)}`).join(' '));
  const last = $derived(points.length - 1);

  function niceTop(max: number): number {
    const step = 10 ** Math.floor(Math.log10(max));
    return [1, 2, 4, 6, 8, 10].map((n) => n * step).find((n) => n >= max && n % 2 === 0) ?? max + (max % 2);
  }
  function day(date: string): string {
    return new Date(`${date}T00:00:00`).toLocaleDateString('en', { month: 'short', day: 'numeric' });
  }
  function follow(event: PointerEvent & { currentTarget: SVGSVGElement }) {
    const px = event.clientX - event.currentTarget.getBoundingClientRect().left;
    const share = (px - PAD.left) / (width - PAD.left - PAD.right);
    at = Math.min(last, Math.max(0, Math.round(share * last)));
  }
  function step(event: KeyboardEvent) {
    const move = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!move) return;
    event.preventDefault();
    at = Math.min(last, Math.max(0, (at ?? last) + move));
  }
</script>

<div class="chart" bind:clientWidth={width}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <svg
    {width}
    height={HEIGHT}
    role="img"
    aria-label={`Open issues from ${day(points[0].date)} to ${day(points[last].date)}: ${points[0].open_issues} to ${points[last].open_issues}`}
    tabindex="0"
    onpointermove={follow}
    onpointerleave={() => (at = null)}
    onkeydown={step}
    onblur={() => (at = null)}
  >
    {#each [0, top / 2, top] as tick (tick)}
      <line class="grid" x1={PAD.left} x2={width - PAD.right} y1={y(tick)} y2={y(tick)} />
      <text x={PAD.left - 8} y={y(tick) + 4} text-anchor="end">{tick}</text>
    {/each}
    <text x={PAD.left} y={HEIGHT - 4}>{day(points[0].date)}</text>
    <text x={width - PAD.right} y={HEIGHT - 4} text-anchor="end">{day(points[last].date)}</text>
    <polygon class="area" points={`${x(0)},${y(0)} ${line} ${x(last)},${y(0)}`} />
    <polyline class="line" points={line} />
    {#if at !== null}
      <line class="cross" x1={x(at)} x2={x(at)} y1={PAD.top} y2={y(0)} />
    {/if}
    <circle class="dot" cx={x(at ?? last)} cy={y(points[at ?? last].open_issues)} r="5" />
    {#if at === null}
      <text class="end" x={x(last) + 10} y={y(points[last].open_issues) + 4}>{points[last].open_issues}</text>
    {/if}
  </svg>
  {#if at !== null}
    <div class="tip" style:left={`${Math.min(Math.max(x(at), 70), width - 70)}px`}>
      <strong>{points[at].open_issues} open</strong>
      <span>{points[at].closed_issues} closed · {day(points[at].date)}</span>
    </div>
  {/if}
</div>
<details>
  <summary class="small muted">Show as table</summary>
  <div class="scroll-y">
    <table>
      <thead><tr><th>Date</th><th>Open</th><th>Closed</th></tr></thead>
      <tbody>
        {#each points as p (p.date)}
          <tr><td>{day(p.date)}</td><td class="num">{p.open_issues}</td><td class="num">{p.closed_issues}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</details>

<style>
  .chart {
    position: relative;
  }
  svg {
    display: block;
    touch-action: pan-y;
  }
  text {
    fill: var(--tx3);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .end {
    fill: var(--tx);
    font-weight: 600;
  }
  .grid {
    stroke: var(--line);
  }
  .cross {
    stroke: var(--line2);
  }
  .area {
    fill: var(--chart);
    opacity: 0.1;
  }
  .line {
    fill: none;
    stroke: var(--chart);
    stroke-width: 2;
    stroke-linejoin: round;
    stroke-linecap: round;
  }
  .dot {
    fill: var(--chart);
    stroke: var(--panel);
    stroke-width: 2;
  }
  .tip {
    position: absolute;
    top: -6px;
    transform: translateX(-50%);
    background: var(--panel2);
    border: 1px solid var(--line2);
    border-radius: 7px;
    padding: 0.35rem 0.6rem;
    font-size: 0.76rem;
    white-space: nowrap;
    pointer-events: none;
  }
  .tip span {
    display: block;
    color: var(--tx2);
  }
  summary {
    cursor: pointer;
    margin-top: 0.4rem;
  }
</style>
