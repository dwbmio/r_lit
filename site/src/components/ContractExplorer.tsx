import { For, Match, Switch, createSignal } from 'solid-js';
import type { Locale } from '@/data/i18n';
import { EXIT_CODES } from '@/data/tools';

interface Props {
  locale: Locale;
}

type Tab = 'envelope' | 'schema' | 'codes';

const ENVELOPE_SAMPLE = `$ mj_atlas pack ./sprites -o ./dist/ui --format godot-tpsheet --json
{
  "contract": 1,
  "ok": true,
  "tool": "mj_atlas",
  "version": "0.6.1",
  "command": "pack",
  "data": {
    "sprites": 48,
    "pages": 1,
    "fill_ratio": 0.942,
    "polygon_mesh": true
  },
  "artifacts": [
    {
      "path": "/project/dist/ui.png",
      "role": "atlas-image",
      "bytes": 184320,
      "sha256": "9a3f...c81e"
    },
    {
      "path": "/project/dist/ui.tpsheet",
      "role": "manifest",
      "bytes": 9412,
      "sha256": "4b21...e09a"
    }
  ],
  "error": null
}`;

const SCHEMA_SAMPLE = `$ ui-trim __schema
{
  "contract": 1,
  "tool": "ui-trim",
  "version": "0.2.0",
  "invocation": {
    "binary": "ui-trim",
    "json_flag": "--json",
    "schema_command": "__schema",
    "interactive": false
  },
  "exit_codes": {
    "0": "ok", "1": "runtime", "2": "usage",
    "3": "input", "4": "external", "5": "partial"
  },
  "commands": [
    {
      "name": "ui-trim",
      "x-effects": "pure",
      "input_schema": {
        "required": ["input", "output"],
        "properties": {
          "padding": { "type": "integer", "default": 6 },
          "remove_red_guides": { "type": "boolean" }
        }
      }
    }
  ]
}`;

export default function ContractExplorer(props: Props) {
  const [tab, setTab] = createSignal<Tab>('envelope');

  return (
    <div class="contract-panel">
      <div class="contract-tabs" role="tablist" aria-label="CLI contract views">
        <button
          type="button"
          role="tab"
          aria-selected={tab() === 'envelope'}
          class={`filter-tab ${tab() === 'envelope' ? 'active' : ''}`}
          onClick={() => setTab('envelope')}
        >
          {props.locale === 'zh' ? '1. --json 统一信封' : '1. --json Envelope'}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab() === 'schema'}
          class={`filter-tab ${tab() === 'schema' ? 'active' : ''}`}
          onClick={() => setTab('schema')}
        >
          {props.locale === 'zh' ? '2. __schema 自省' : '2. __schema Introspection'}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab() === 'codes'}
          class={`filter-tab ${tab() === 'codes' ? 'active' : ''}`}
          onClick={() => setTab('codes')}
        >
          {props.locale === 'zh' ? '3. 退出码 0–5' : '3. Exit Codes 0–5'}
        </button>
      </div>

      <div class="contract-body">
        <Switch>
          <Match when={tab() === 'envelope'}>
            <pre class="code-block"><code>{ENVELOPE_SAMPLE}</code></pre>
          </Match>
          <Match when={tab() === 'schema'}>
            <pre class="code-block"><code>{SCHEMA_SAMPLE}</code></pre>
          </Match>
          <Match when={tab() === 'codes'}>
            <table class="exit-table">
              <thead>
                <tr>
                  <th>{props.locale === 'zh' ? '退出码' : 'Code'}</th>
                  <th>error.kind</th>
                  <th>{props.locale === 'zh' ? '语义' : 'Meaning'}</th>
                </tr>
              </thead>
              <tbody>
                <For each={EXIT_CODES}>
                  {(row) => (
                    <tr>
                      <td>
                        <span class={`badge ${row.code === 0 ? 'badge-emerald' : row.code === 5 ? 'badge-gold' : 'badge-magenta'}`}>
                          {row.code}
                        </span>
                      </td>
                      <td><code>{row.kind}</code></td>
                      <td style={{ color: 'var(--text-dim)' }}>
                        {props.locale === 'zh' ? row.zh : row.en}
                      </td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </Match>
        </Switch>
      </div>
    </div>
  );
}
