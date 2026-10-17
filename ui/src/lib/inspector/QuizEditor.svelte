<script lang="ts">
  import Icon from '../Icon.svelte';
  import { ed } from '../store.svelte';
  import type { Obj, QuizBox, Question } from '../types';
  import ColorField from './ColorField.svelte';
  import RichInput from './RichInput.svelte';

  let { obj }: { obj: Obj } = $props();

  const quiz = $derived(obj.kind as QuizBox);
  const uid = (p: string) => `${p}-${Math.random().toString(36).slice(2, 7)}`;

  function change(label: string, fn: (q: QuizBox) => void) {
    return ed.updateObjects(label, [obj.id], (o) => {
      if (o.kind.type === 'quiz') fn(o.kind);
    });
  }

  const addQuestion = () =>
    change('Add question', (q) =>
      q.questions.push({
        id: uid('q'),
        text: '<p>New question</p>',
        answers: [
          { id: uid('a'), text: 'Correct answer', correct: true },
          { id: uid('a'), text: 'Another answer' },
        ],
      } satisfies Question),
    );

  let open = $state<Record<string, boolean>>({});
  $effect(() => {
    // Open the first question by default.
    const first = quiz.questions[0]?.id;
    if (first && !(first in open)) open[first] = true;
  });
</script>

<div class="grid2">
  <label class="field"><span>Title</span><input type="text" value={quiz.title ?? ''} onchange={(e) => change('Quiz title', (q) => (q.title = e.currentTarget.value || undefined))} /></label>
  <label class="field"><span>Layout</span>
    <select value={quiz.layout ?? 'paged'} onchange={(e) => change('Quiz layout', (q) => (q.layout = e.currentTarget.value as 'paged'))}>
      <option value="paged">One question at a time</option>
      <option value="scroll">All questions on one page</option>
    </select>
  </label>
</div>
<div class="row" style="margin-top:8px">
  <div class="grow"><ColorField label="Accent colour" value={quiz.accent} alpha={false} onchange={(v) => change('Quiz colour', (q) => (q.accent = v))} /></div>
</div>
<label class="check"><input type="checkbox" checked={quiz.show_missed !== false} onchange={(e) => change('Quiz option', (q) => (q.show_missed = e.currentTarget.checked))} /> Reveal correct answers that were missed</label>
<label class="check"><input type="checkbox" checked={quiz.allow_reset !== false} onchange={(e) => change('Quiz option', (q) => (q.allow_reset = e.currentTarget.checked))} /> Show a Reset button</label>

{#each quiz.questions as q, qi (q.id)}
  <div class="q" class:open={open[q.id]}>
    <div class="qhead">
      <button class="toggle" onclick={() => (open[q.id] = !open[q.id])}><span class="chev" class:o={open[q.id]}>›</span> Question {qi + 1}</button>
      <span class="count muted">{q.answers.length} answers</span>
      <div class="spacer"></div>
      <button class="icon-btn tiny" disabled={qi === 0} onclick={() => change('Move question', (z) => z.questions.splice(qi - 1, 0, z.questions.splice(qi, 1)[0]))} title="Move up"><Icon name="up" size={13} /></button>
      <button class="icon-btn tiny" disabled={qi === quiz.questions.length - 1} onclick={() => change('Move question', (z) => z.questions.splice(qi + 1, 0, z.questions.splice(qi, 1)[0]))} title="Move down"><Icon name="down" size={13} /></button>
      <button class="icon-btn tiny" onclick={() => change('Delete question', (z) => z.questions.splice(qi, 1))} title="Delete question"><Icon name="trash" size={13} /></button>
    </div>

    {#if open[q.id]}
      <div class="qbody">
        <RichInput value={q.text} onchange={(h) => change('Edit question', (z) => (z.questions[qi].text = h))} placeholder="Question" />

        <div class="answers">
          {#each q.answers as a, ai (a.id)}
            <div class="ans" class:correct={a.correct}>
              <div class="arow">
                <input type="checkbox" checked={!!a.correct} title="This answer is correct" onchange={(e) => change('Mark answer', (z) => (z.questions[qi].answers[ai].correct = e.currentTarget.checked))} />
                <div class="grow"><RichInput value={a.text} onchange={(h) => change('Edit answer', (z) => (z.questions[qi].answers[ai].text = h))} /></div>
                <button class="icon-btn tiny" onclick={() => change('Delete answer', (z) => z.questions[qi].answers.splice(ai, 1))} title="Delete answer"><Icon name="close" size={13} /></button>
              </div>
              <details open={!!a.feedback}>
                <summary>Feedback for this answer</summary>
                <RichInput value={a.feedback ?? ''} onchange={(h) => change('Edit feedback', (z) => (z.questions[qi].answers[ai].feedback = h || undefined))} />
              </details>
            </div>
          {/each}
          <button class="btn small" onclick={() => change('Add answer', (z) => z.questions[qi].answers.push({ id: uid('a'), text: 'New answer' }))}><Icon name="plus" size={13} /> Add answer</button>
        </div>

        <div class="field" style="margin-top:8px">
          <span>Explanation shown after checking</span>
          <RichInput value={q.explanation ?? ''} onchange={(h) => change('Edit explanation', (z) => (z.questions[qi].explanation = h || undefined))} />
        </div>
      </div>
    {/if}
  </div>
{/each}

<button class="btn small" style="margin-top:8px" onclick={addQuestion}><Icon name="plus" size={13} /> Add question</button>

<style>
  .q { margin-top: 8px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-2); }
  .qhead { display: flex; align-items: center; gap: 4px; padding: 4px 6px 4px 8px; }
  .toggle { display: inline-flex; align-items: center; gap: 4px; padding: 0; border: 0; background: transparent; cursor: pointer; font-weight: 600; color: inherit; }
  .chev { display: inline-block; width: 10px; transition: transform 0.12s; }
  .chev.o { transform: rotate(90deg); }
  .count { font-size: 11px; }
  .qbody { display: flex; flex-direction: column; gap: 8px; padding: 0 8px 8px; }
  .answers { display: flex; flex-direction: column; gap: 6px; }
  .ans { padding: 6px; border: 1px solid var(--line); border-left: 3px solid var(--line-strong); border-radius: 6px; background: var(--panel); }
  .ans.correct { border-left-color: var(--ok); }
  .arow { display: flex; align-items: flex-start; gap: 6px; }
  .arow input[type='checkbox'] { margin-top: 7px; }
  details { margin-top: 4px; }
  summary { cursor: pointer; color: var(--muted); font-size: 11px; }
</style>
