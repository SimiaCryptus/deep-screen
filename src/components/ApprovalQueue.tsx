import React, { useEffect, useState } from 'react';
import { Check, Copy, KeyRound, Pencil, Plus, Save, ShieldCheck, Trash2, X } from 'lucide-react';
import {
  api,
  type ApprovalRequest,
  type AuthTokenRecord,
  type Operation,
  type PolicyRequest,
  type PolicyRule,
  type WrapperStatusView,
} from '../api/client';

import type { PolicyRuleFilter } from '../urlState';

interface Props {
  workspace: string;
  ruleFilter: PolicyRuleFilter;
  onRuleFilterChange: (filter: PolicyRuleFilter) => void;
  onChanged: () => void;
}

interface RuleDraft {
  effect: 'allow' | 'ask' | 'deny';
  principalsText: string;
  workspacesText: string;
  prefixesText: string;
  commandRegex: string;
  interactiveMode: 'any' | 'false' | 'true';
  requireWrapper: string;
  reason: string;
}

function ruleToDraft(r: PolicyRule): RuleDraft {
  return {
    effect: r.effect,
    principalsText: r.principals.join(', '),
    workspacesText: r.workspaces.join(', '),
    prefixesText: r.command_prefix.map((p) => p.join(' ')).join('\n'),
    commandRegex: r.command_regex ?? '',
    interactiveMode: r.interactive === true ? 'true' : r.interactive === false ? 'false' : 'any',
    requireWrapper: r.require_wrapper ?? '',
    reason: r.reason ?? '',
  };
}

function draftToPayload(d: RuleDraft) {
  const principals = d.principalsText
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  const workspaces = d.workspacesText
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  const command_prefix = d.prefixesText
    .split('\n')
    .map((line) => line.trim().split(/\s+/).filter(Boolean))
    .filter((arr) => arr.length > 0);
  const interactive =
    d.interactiveMode === 'true' ? true : d.interactiveMode === 'false' ? false : null;
  return {
    effect: d.effect,
    principals,
    workspaces,
    command_prefix,
    command_regex: d.commandRegex.trim() || null,
    interactive,
    require_wrapper: d.requireWrapper.trim() || null,
    reason: d.reason.trim() || null,
  };
}

export const ApprovalQueue: React.FC<Props> = ({
  workspace,
  ruleFilter,
  onRuleFilterChange,
  onChanged,
}) => {
  const [items, setItems] = useState<{ approval: ApprovalRequest; operation?: Operation }[]>([]);
  const [policyRequests, setPolicyRequests] = useState<PolicyRequest[]>([]);
  const [tokens, setTokens] = useState<AuthTokenRecord[]>([]);
  const [rules, setRules] = useState<PolicyRule[]>([]);
  const [wrappers, setWrappers] = useState<WrapperStatusView[]>([]);
  const [sectionTab, setSectionTab] = useState<'queue' | 'rules' | 'keys' | 'evaluator'>(() =>
    ruleFilter !== 'all' ? 'rules' : 'queue'
  );
  const setRuleFilter = onRuleFilterChange;

  // Coin agent key form
  const [agentPlatform, setAgentPlatform] = useState('claude-code');
  const [keyLabel, setKeyLabel] = useState('');
  const [preauthPrefixes, setPreauthPrefixes] = useState('git status\ncargo test');
  const [keyRequireWrapper, setKeyRequireWrapper] = useState('');
  const [scopeToWorkspace, setScopeToWorkspace] = useState(true);
  const [coinedResult, setCoinedResult] = useState<{
    token: string;
    principalId: string;
    rulesCount: number;
  } | null>(null);
  const [copiedToken, setCopiedToken] = useState(false);

  // Add standing policy rule form
  const [newRule, setNewRule] = useState<RuleDraft>({
    effect: 'allow',
    principalsText: 'agent:*',
    workspacesText: workspace,
    prefixesText: 'npm test',
    commandRegex: '',
    interactiveMode: 'any',
    requireWrapper: '',
    reason: '',
  });
  const [editingRuleId, setEditingRuleId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState<RuleDraft | null>(null);
  const [policyError, setPolicyError] = useState<string | null>(null);

  // Dry-run policy evaluator
  const [testCmd, setTestCmd] = useState('bash -c "echo hello"');
  const [testPrincipal, setTestPrincipal] = useState('agent:claude-code');
  const [testResult, setTestResult] = useState<{ effect: string; matched_rule: string; reason: string } | null>(null);

  useEffect(() => {
    setNewRule((prev) => (prev.workspacesText ? prev : { ...prev, workspacesText: workspace }));
  }, [workspace]);

  const load = async () => {
    const [aprRes, preqRes, tokRes, ruleRes, wrapRes] = await Promise.all([
      api.listApprovals(false),
      api.listPolicyRequests(false),
      api.listTokens(),
      api.listPolicyRules(),
      api.listWrappers().catch(() => ({ wrappers: [] as WrapperStatusView[] })),
    ]);
    setItems(aprRes.approvals);
    setPolicyRequests(preqRes.requests);
    setTokens(tokRes.tokens);
    setRules(ruleRes.rules);
    setWrappers(wrapRes.wrappers);
  };

  useEffect(() => {
    void load();
  }, []);

  const decide = async (id: string, approve: boolean, saveRule = false) => {
    await api.decideApproval(id, approve, undefined, saveRule);
    await load();
    onChanged();
  };

  const decidePolicyReq = async (id: string, approve: boolean) => {
    await api.decidePolicyRequest(id, approve);
    await load();
    onChanged();
  };

  const handleCoinKey = async (e: React.FormEvent) => {
    e.preventDefault();
    const platform = agentPlatform.trim();
    if (!platform) return;
    const preauthorizations = preauthPrefixes
      .split('\n')
      .map((line) => line.trim().split(/\s+/).filter(Boolean))
      .filter((arr) => arr.length > 0)
      .map((command_prefix) => ({
        command_prefix,
        workspaces: scopeToWorkspace && workspace ? [workspace] : [],
        require_wrapper: keyRequireWrapper || null,
      }));
    const res = await api.createToken({
      agent_platform: platform,
      label: keyLabel.trim() || undefined,
      preauthorizations,
    });
    setCoinedResult({
      token: res.token,
      principalId: res.record.principal_id,
      rulesCount: res.rules_created.length,
    });
    setKeyLabel('');
    await load();
  };

  const handleRevokeToken = async (id: string) => {
    await api.revokeToken(id);
    await load();
  };

  const handleAddRule = async (e: React.FormEvent) => {
    e.preventDefault();
    setPolicyError(null);
    const payload = draftToPayload(newRule);
    if (payload.command_prefix.length === 0 && !payload.command_regex) {
      setPolicyError('Provide at least one command prefix or a command regex.');
      return;
    }
    try {
      await api.addPolicyRule(payload);
      setNewRule((prev) => ({ ...prev, prefixesText: '', commandRegex: '', reason: '' }));
      await load();
    } catch (err) {
      setPolicyError(err instanceof Error ? err.message : 'Failed to save policy rule');
    }
  };

  const handleSaveEdit = async (ruleId: string) => {
    if (!editDraft) return;
    setPolicyError(null);
    const payload = draftToPayload(editDraft);
    if (payload.command_prefix.length === 0 && !payload.command_regex) {
      setPolicyError('Provide at least one command prefix or a command regex.');
      return;
    }
    try {
      await api.updatePolicyRule(ruleId, payload);
      setEditingRuleId(null);
      setEditDraft(null);
      await load();
    } catch (err) {
      setPolicyError(err instanceof Error ? err.message : 'Failed to update policy rule');
    }
  };

  const handleDeleteRule = async (id: string) => {
    await api.deletePolicyRule(id);
    if (editingRuleId === id) {
      setEditingRuleId(null);
      setEditDraft(null);
    }
    await load();
  };

  const runPolicyTest = async (e: React.FormEvent) => {
    e.preventDefault();
    const argv = testCmd.trim().split(/\s+/).filter(Boolean);
    const res = await api.evaluatePolicy({
      principal_id: testPrincipal,
      workspace,
      command: argv,
      interactive: false,
    });
    setTestResult(res);
  };

  const filteredRules = rules.filter((r) => {
    if (ruleFilter === 'allow') return r.effect === 'allow';
    if (ruleFilter === 'guard') return r.effect === 'ask' || r.effect === 'deny';
    return true;
  });

  const allowCount = rules.filter((r) => r.effect === 'allow').length;
  const pendingApprovalCount =
    items.filter((i) => i.approval.status === 'pending').length +
    policyRequests.filter((r) => r.status === 'pending').length;
  const activeTokenCount = tokens.filter((t) => !t.revoked_at_ms).length;
  const principalSuggestions = Array.from(
    new Set(['agent:*', ...tokens.filter((t) => !t.revoked_at_ms).map((t) => t.principal_id)])
  );

  return (
    <div className="space-y-4">
      <datalist id="dscr-principal-suggestions">
        {principalSuggestions.map((p) => (
          <option key={p} value={p} />
        ))}
      </datalist>

      {/* Above-the-fold Approvals & Policy Section Tabs */}
      <div className="flex flex-wrap items-center gap-1.5 border-b border-[var(--border)] pb-2">
        {(
          [
            {
              id: 'queue' as const,
              label: 'Approvals & Preauth',
              count: pendingApprovalCount,
              warn: pendingApprovalCount > 0,
            },
            {
              id: 'rules' as const,
              label: 'Policy Rules',
              count: rules.length,
              warn: false,
            },
            {
              id: 'keys' as const,
              label: 'Agent Keys',
              count: activeTokenCount,
              warn: false,
            },
            {
              id: 'evaluator' as const,
              label: 'Dry-Run Evaluator',
              count: null,
              warn: false,
            },
          ] as const
        ).map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => setSectionTab(t.id)}
            className={`inline-flex items-center gap-1.5 text-xs px-3 py-1.5 rounded-md border cursor-pointer ${
              sectionTab === t.id
                ? 'bg-[var(--accent)] text-slate-950 border-transparent font-semibold'
                : 'border-[var(--border)] bg-[var(--surface)] hover:bg-[var(--surface-alt)]'
            }`}
          >
            <span>{t.label}</span>
            {t.count !== null && (
              <span
                className={`text-[10px] px-1.5 py-0.2 rounded-full font-mono ${
                  sectionTab === t.id
                    ? 'bg-slate-950/20 text-slate-950'
                    : t.warn
                    ? 'bg-amber-500/20 text-amber-300'
                    : 'bg-[var(--surface-alt)] dscr-muted'
                }`}
              >
                {t.count}
              </span>
            )}
          </button>
        ))}
      </div>

      {/* HITL Approval Queue & Preauthorization Requests */}
      {sectionTab === 'queue' && (
      <div className="space-y-4">
      <section className="dscr-card p-4 space-y-3">
        <h2 className="text-sm font-semibold flex items-center gap-2">
          <ShieldCheck className="w-4 h-4 text-[var(--accent)]" />
          Human-in-the-Loop Approval Queue
        </h2>
        {items.length === 0 ? (
          <p className="text-xs dscr-muted">No approval requests recorded yet.</p>
        ) : (
          <div className="space-y-2.5">
            {items.map(({ approval, operation }) => (
              <div
                key={approval.id}
                className="p-3.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div className="font-mono text-xs font-semibold">
                      {operation?.spec.command.join(' ') ?? approval.op_id}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      Requested by <strong>{approval.requested_by}</strong> · rule:{' '}
                      <code>{approval.matched_rule}</code> · {approval.reason}
                    </div>
                  </div>
                  <span className="text-[10px] uppercase font-semibold px-2 py-0.5 rounded-full border border-[var(--border)]">
                    {approval.status}
                  </span>
                </div>
                {operation?.intent.summary && (
                  <div className="text-xs dscr-muted">Intent: {operation.intent.summary}</div>
                )}
                {approval.status === 'pending' && (
                  <div className="flex flex-wrap gap-2 pt-1">
                    <button
                      onClick={() => void decide(approval.id, true, false)}
                      className="inline-flex items-center gap-1 text-xs px-3 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                    >
                      <Check className="w-3.5 h-3.5" /> Approve Once
                    </button>
                    <button
                      onClick={() => void decide(approval.id, true, true)}
                      title="Approve this command and save a standing Allow Always preapproval policy below"
                      className="inline-flex items-center gap-1 text-xs px-3 py-1 rounded bg-sky-500/20 text-sky-300 border border-sky-500/40 cursor-pointer"
                    >
                      <Check className="w-3.5 h-3.5" /> Allow Always (Save Policy)
                    </button>
                    <button
                      onClick={() => void decide(approval.id, false, false)}
                      className="inline-flex items-center gap-1 text-xs px-3 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                    >
                      <X className="w-3.5 h-3.5" /> Deny
                    </button>
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Agent Preauthorization Policy Requests */}
      <section className="dscr-card p-4 space-y-3">
        <div>
          <h3 className="text-sm font-semibold flex items-center gap-2">
            <KeyRound className="w-4 h-4 text-sky-400" />
            Preauthorization Policy Requests ({policyRequests.length})
          </h3>
          <p className="text-xs dscr-muted mt-0.5">
            Agents and scripts can request standing preauthorization policies via MCP (
            <code>request_preauthorization</code>) or HTTP (<code>POST /api/v1/policy/requests</code>). Requested
            policies are never active until approved here.
          </p>
        </div>
        {policyRequests.length === 0 ? (
          <p className="text-xs dscr-muted">No preauthorization policy requests yet.</p>
        ) : (
          <div className="space-y-2.5">
            {policyRequests.map((preq) => (
              <div
                key={preq.id}
                className="p-3.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] space-y-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div className="font-mono text-xs font-semibold">
                      {preq.command_prefix.map((p) => p.join(' ')).join(' | ')}
                      {preq.command_prefix.length > 0 && preq.command_regex ? ' · ' : ''}
                      {preq.command_regex ? `/${preq.command_regex}/` : ''}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      Requested by <strong>{preq.requested_by}</strong> · workspace:{' '}
                      <code>{preq.workspace}</code>
                      {preq.interactive !== null && preq.interactive !== undefined
                        ? ` · ${preq.interactive ? 'PTY only' : 'non-PTY only'}`
                        : ''}
                    </div>
                  </div>
                  <span className="text-[10px] uppercase font-semibold px-2 py-0.5 rounded-full border border-[var(--border)]">
                    {preq.status}
                  </span>
                </div>
                <div className="text-xs dscr-muted">Reason: {preq.reason}</div>
                {preq.applied_rule_id && (
                  <div className="text-[11px] text-emerald-300">
                    Applied standing rule: <code>{preq.applied_rule_id}</code>
                  </div>
                )}
                {preq.status === 'pending' && (
                  <div className="flex flex-wrap gap-2 pt-1">
                    <button
                      onClick={() => void decidePolicyReq(preq.id, true)}
                      className="inline-flex items-center gap-1 text-xs px-3 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                    >
                      <Check className="w-3.5 h-3.5" /> Approve &amp; Apply Policy
                    </button>
                    <button
                      onClick={() => void decidePolicyReq(preq.id, false)}
                      className="inline-flex items-center gap-1 text-xs px-3 py-1 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40 cursor-pointer"
                    >
                      <X className="w-3.5 h-3.5" /> Deny
                    </button>
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </section>
      </div>
      )}

      {/* Standing Preapproval & Policy Rules */}
      {sectionTab === 'rules' && (
      <section className="dscr-card p-4 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold">
              Standing Preapproval &amp; Policy Rules ({rules.length})
            </h3>
            <p className="text-xs dscr-muted mt-0.5">
              Configure preauthorized calls (<code>allow</code>), review gates (<code>ask</code>), or blocks (
              <code>deny</code>). Rules saved via <strong>Allow Always</strong> or coined agent keys appear here and
              can be edited or removed at any time.
            </p>
          </div>
          <div className="inline-flex items-center gap-1 text-[11px]">
            {(
              [
                { id: 'all', label: `All (${rules.length})` },
                { id: 'allow', label: `Preauthorized (${allowCount})` },
                { id: 'guard', label: `Ask / Deny (${rules.length - allowCount})` },
              ] as const
            ).map((f) => (
              <button
                key={f.id}
                type="button"
                onClick={() => setRuleFilter(f.id)}
                className={`px-2 py-1 rounded border cursor-pointer ${
                  ruleFilter === f.id
                    ? 'bg-[var(--surface-alt)] text-[var(--accent)] border-[var(--accent)] font-medium'
                    : 'border-[var(--border)] dscr-muted hover:text-[var(--text)]'
                }`}
              >
                {f.label}
              </button>
            ))}
          </div>
        </div>

        {policyError && (
          <div className="text-xs p-2.5 rounded-lg bg-rose-500/15 border border-rose-500/40 text-rose-300">
            {policyError}
          </div>
        )}

        {/* Create new standing preauthorization / policy rule */}
        <form
          onSubmit={handleAddRule}
          className="p-3 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] space-y-2.5 text-xs"
        >
          <div className="font-semibold text-[11px] uppercase tracking-wider dscr-muted">
            Add Standing Preauthorization / Policy Rule
          </div>
          <div className="grid grid-cols-1 md:grid-cols-12 gap-2">
            <div className="md:col-span-2 space-y-1">
              <label className="block text-[11px] dscr-muted">Effect</label>
              <select
                value={newRule.effect}
                onChange={(e) =>
                  setNewRule({ ...newRule, effect: e.target.value as 'allow' | 'ask' | 'deny' })
                }
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
              >
                <option value="allow">allow (preauthorize)</option>
                <option value="ask">ask (require approval)</option>
                <option value="deny">deny (block)</option>
              </select>
            </div>
            <div className="md:col-span-4 space-y-1">
              <label className="block text-[11px] dscr-muted">Principals (comma-separated)</label>
              <input
                list="dscr-principal-suggestions"
                value={newRule.principalsText}
                onChange={(e) => setNewRule({ ...newRule, principalsText: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                placeholder="agent:* or agent:claude-code:key_..."
              />
            </div>
            <div className="md:col-span-4 space-y-1">
              <label className="block text-[11px] dscr-muted">Workspaces (comma-separated, blank = any)</label>
              <input
                value={newRule.workspacesText}
                onChange={(e) => setNewRule({ ...newRule, workspacesText: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                placeholder={workspace || '/path/to/workspace'}
              />
            </div>
            <div className="md:col-span-2 space-y-1">
              <label className="block text-[11px] dscr-muted">Mode</label>
              <select
                value={newRule.interactiveMode}
                onChange={(e) =>
                  setNewRule({
                    ...newRule,
                    interactiveMode: e.target.value as 'any' | 'false' | 'true',
                  })
                }
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
              >
                <option value="any">Any</option>
                <option value="false">Non-PTY only</option>
                <option value="true">PTY only</option>
              </select>
            </div>
            <div className="md:col-span-5 space-y-1">
              <label className="block text-[11px] dscr-muted">Command prefixes (one per line)</label>
              <textarea
                rows={2}
                value={newRule.prefixesText}
                onChange={(e) => setNewRule({ ...newRule, prefixesText: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                placeholder="cargo test&#10;npm run lint"
              />
            </div>
            <div className="md:col-span-4 space-y-1">
              <label className="block text-[11px] dscr-muted">Command regex (optional)</label>
              <input
                value={newRule.commandRegex}
                onChange={(e) => setNewRule({ ...newRule, commandRegex: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                placeholder="^pytest\s+tests/"
              />
            </div>
            <div className="md:col-span-3 space-y-1">
              <label className="block text-[11px] dscr-muted">Require Wrapper (auto-applied)</label>
              <select
                value={newRule.requireWrapper}
                onChange={(e) => setNewRule({ ...newRule, requireWrapper: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
              >
                <option value="">None</option>
                {wrappers
                  .filter((w) => w.enabled)
                  .map((w) => (
                    <option key={w.id} value={w.id}>
                      {w.name}
                    </option>
                  ))}
              </select>
            </div>
            <div className="md:col-span-12 space-y-1">
              <label className="block text-[11px] dscr-muted">Reason (optional)</label>
              <input
                value={newRule.reason}
                onChange={(e) => setNewRule({ ...newRule, reason: e.target.value })}
                className="w-full px-2.5 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
                placeholder="Safe test command (sandboxed via jai)"
              />
            </div>
          </div>
          <div className="flex justify-end">
            <button
              type="submit"
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded bg-[var(--accent)] text-slate-950 font-semibold cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" /> Save Standing Policy
            </button>
          </div>
        </form>

        {/* List & Inline Edit standing rules */}
        <div className="space-y-2">
          {filteredRules.length === 0 ? (
            <p className="text-xs dscr-muted">No policy rules match this filter.</p>
          ) : (
            filteredRules.map((r) => {
              const isEditing = editingRuleId === r.id && editDraft !== null;
              if (isEditing && editDraft) {
                return (
                  <div
                    key={r.id}
                    className="p-3 rounded-lg bg-[var(--surface-alt)] border border-[var(--accent)] space-y-2.5 text-xs"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-semibold">
                        Editing policy <code>{r.id}</code>
                      </span>
                      <div className="flex items-center gap-1.5">
                        <button
                          type="button"
                          onClick={() => void handleSaveEdit(r.id)}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-emerald-500/20 text-emerald-300 border border-emerald-500/40 cursor-pointer"
                        >
                          <Save className="w-3 h-3" /> Save
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setEditingRuleId(null);
                            setEditDraft(null);
                          }}
                          className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-[var(--border)] hover:bg-[var(--surface)] cursor-pointer"
                        >
                          <X className="w-3 h-3" /> Cancel
                        </button>
                      </div>
                    </div>
                    <div className="grid grid-cols-1 md:grid-cols-12 gap-2">
                      <div className="md:col-span-2 space-y-1">
                        <label className="block text-[11px] dscr-muted">Effect</label>
                        <select
                          value={editDraft.effect}
                          onChange={(e) =>
                            setEditDraft({
                              ...editDraft,
                              effect: e.target.value as 'allow' | 'ask' | 'deny',
                            })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
                        >
                          <option value="allow">allow</option>
                          <option value="ask">ask</option>
                          <option value="deny">deny</option>
                        </select>
                      </div>
                      <div className="md:col-span-4 space-y-1">
                        <label className="block text-[11px] dscr-muted">Principals</label>
                        <input
                          list="dscr-principal-suggestions"
                          value={editDraft.principalsText}
                          onChange={(e) =>
                            setEditDraft({ ...editDraft, principalsText: e.target.value })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                        />
                      </div>
                      <div className="md:col-span-4 space-y-1">
                        <label className="block text-[11px] dscr-muted">Workspaces</label>
                        <input
                          value={editDraft.workspacesText}
                          onChange={(e) =>
                            setEditDraft({ ...editDraft, workspacesText: e.target.value })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                        />
                      </div>
                      <div className="md:col-span-2 space-y-1">
                        <label className="block text-[11px] dscr-muted">Mode</label>
                        <select
                          value={editDraft.interactiveMode}
                          onChange={(e) =>
                            setEditDraft({
                              ...editDraft,
                              interactiveMode: e.target.value as 'any' | 'false' | 'true',
                            })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
                        >
                          <option value="any">Any</option>
                          <option value="false">Non-PTY</option>
                          <option value="true">PTY</option>
                        </select>
                      </div>
                      <div className="md:col-span-5 space-y-1">
                        <label className="block text-[11px] dscr-muted">
                          Command prefixes (one per line)
                        </label>
                        <textarea
                          rows={2}
                          value={editDraft.prefixesText}
                          onChange={(e) =>
                            setEditDraft({ ...editDraft, prefixesText: e.target.value })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                        />
                      </div>
                      <div className="md:col-span-4 space-y-1">
                        <label className="block text-[11px] dscr-muted">Command regex</label>
                        <input
                          value={editDraft.commandRegex}
                          onChange={(e) =>
                            setEditDraft({ ...editDraft, commandRegex: e.target.value })
                          }
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)] font-mono"
                        />
                      </div>
                      <div className="md:col-span-3 space-y-1">
                        <label className="block text-[11px] dscr-muted">Reason</label>
                        <input
                          value={editDraft.reason}
                          onChange={(e) => setEditDraft({ ...editDraft, reason: e.target.value })}
                          className="w-full px-2 py-1.5 rounded bg-[var(--surface)] border border-[var(--border)]"
                        />
                      </div>
                    </div>
                  </div>
                );
              }

              return (
                <div
                  key={r.id}
                  className="flex flex-wrap items-center justify-between gap-2 p-2.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] text-xs"
                >
                  <div className="space-y-0.5 min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <span
                        className={`text-[10px] uppercase font-semibold px-1.5 py-0.5 rounded border ${
                          r.effect === 'allow'
                            ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/40'
                            : r.effect === 'deny'
                              ? 'bg-rose-500/15 text-rose-300 border-rose-500/40'
                              : 'bg-amber-500/15 text-amber-300 border-amber-500/40'
                        }`}
                      >
                        {r.effect === 'allow' ? 'allow · preauthorized' : r.effect}
                      </span>
                      <code className="font-semibold">{r.id}</code>
                      <span className="dscr-muted">
                        principals: <code>{r.principals.join(', ') || '*'}</code>
                      </span>
                      {r.interactive !== null && r.interactive !== undefined && (
                        <span className="text-[10px] px-1.5 py-0.5 rounded bg-[var(--surface)] border border-[var(--border)]">
                          {r.interactive ? 'PTY only' : 'non-PTY only'}
                        </span>
                      )}
                      {r.require_wrapper && (
                        <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-violet-500/15 text-violet-300 border border-violet-500/35">
                          requires:{r.require_wrapper}
                        </span>
                      )}
                    </div>
                    <div className="text-[11px] dscr-muted font-mono break-all">
                      {r.command_prefix.length > 0
                        ? r.command_prefix.map((p) => p.join(' ')).join(' | ')
                        : ''}
                      {r.command_prefix.length > 0 && r.command_regex ? ' · ' : ''}
                      {r.command_regex ? `/${r.command_regex}/` : ''}
                      {r.command_prefix.length === 0 && !r.command_regex ? '*' : ''}
                      {r.workspaces.length > 0 ? ` @ ${r.workspaces.join(', ')}` : ' @ *'}
                    </div>
                    {r.reason && <div className="text-[11px] dscr-muted">{r.reason}</div>}
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      onClick={() => {
                        setPolicyError(null);
                        setEditingRuleId(r.id);
                        setEditDraft(ruleToDraft(r));
                      }}
                      className="inline-flex items-center gap-1 px-2 py-1 rounded text-[11px] border border-[var(--border)] hover:bg-[var(--surface)] cursor-pointer"
                    >
                      <Pencil className="w-3 h-3" /> Edit
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleDeleteRule(r.id)}
                      className="inline-flex items-center gap-1 px-2 py-1 rounded text-[11px] border border-[var(--border)] hover:bg-rose-500/15 hover:text-rose-300 hover:border-rose-500/40 cursor-pointer"
                    >
                      <Trash2 className="w-3 h-3" /> Remove
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </section>
      )}

      {/* Agent Keys (MCP) & Preauthorizations */}
      {sectionTab === 'keys' && (
      <section className="dscr-card p-4 space-y-4">
        <div>
          <h3 className="text-sm font-semibold flex items-center gap-2">
            <KeyRound className="w-4 h-4 text-[var(--accent)]" />
            MCP Agent Keys &amp; Preauthorizations
          </h3>
          <p className="text-xs dscr-muted mt-0.5">
            Coin a scoped key for an AI agent with optional preauthorized command prefixes. Agents connecting without a
            key are auto-assigned an isolated key by the server and require manual approval.
          </p>
        </div>

        <form onSubmit={handleCoinKey} className="grid grid-cols-1 md:grid-cols-12 gap-2.5 text-xs">
          <div className="md:col-span-3 space-y-1">
            <label className="block dscr-muted text-[11px]">Agent Platform</label>
            <input
              value={agentPlatform}
              onChange={(e) => setAgentPlatform(e.target.value)}
              className="w-full px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
              placeholder="claude-code"
              required
            />
          </div>
          <div className="md:col-span-3 space-y-1">
            <label className="block dscr-muted text-[11px]">Label (optional)</label>
            <input
              value={keyLabel}
              onChange={(e) => setKeyLabel(e.target.value)}
              className="w-full px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)]"
              placeholder="Frontend refactor agent"
            />
          </div>
          <div className="md:col-span-6 space-y-1">
            <label className="block dscr-muted text-[11px]">
              Preauthorized command prefixes (one per line, optional)
            </label>
            <textarea
              rows={2}
              value={preauthPrefixes}
              onChange={(e) => setPreauthPrefixes(e.target.value)}
              className="w-full px-2.5 py-1.5 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
              placeholder="cargo test&#10;npm run lint"
            />
          </div>
          <div className="md:col-span-12 flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-3">
              <label className="inline-flex items-center gap-1.5 dscr-muted cursor-pointer">
                <input
                  type="checkbox"
                  checked={scopeToWorkspace}
                  onChange={(e) => setScopeToWorkspace(e.target.checked)}
                />
                <span>Scope preauthorizations to current workspace ({workspace || 'all'})</span>
              </label>
              <label className="inline-flex items-center gap-1.5 dscr-muted">
                <span>Require wrapper:</span>
                <select
                  value={keyRequireWrapper}
                  onChange={(e) => setKeyRequireWrapper(e.target.value)}
                  className="px-2 py-1 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono text-[11px]"
                >
                  <option value="">None</option>
                  {wrappers
                    .filter((w) => w.enabled)
                    .map((w) => (
                      <option key={w.id} value={w.id}>
                        {w.name}
                      </option>
                    ))}
                </select>
              </label>
            </div>
            <button
              type="submit"
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded bg-[var(--accent)] text-slate-950 font-semibold cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" /> Coin Agent Key
            </button>
          </div>
        </form>

        {coinedResult && (
          <div className="p-3.5 rounded-lg bg-emerald-500/10 border border-emerald-500/40 space-y-2 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-emerald-300">
                Coined Key for <code>{coinedResult.principalId}</code> ({coinedResult.rulesCount} preauth rule
                {coinedResult.rulesCount === 1 ? '' : 's'})
              </span>
              <button
                onClick={async () => {
                  await navigator.clipboard.writeText(coinedResult.token);
                  setCopiedToken(true);
                  setTimeout(() => setCopiedToken(false), 1800);
                }}
                className="inline-flex items-center gap-1 px-2 py-1 rounded border border-emerald-500/40 text-emerald-300 hover:bg-emerald-500/20 cursor-pointer"
              >
                {copiedToken ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
                {copiedToken ? 'Copied' : 'Copy Key'}
              </button>
            </div>
            <div className="font-mono text-[11px] p-2 rounded bg-[#0b1120] text-emerald-200 break-all border border-[var(--border)]">
              {coinedResult.token}
            </div>
            <p className="text-[11px] dscr-muted">
              Save this key now — it is hashed in SQLite and will not be shown again. Pass it as{' '}
              <code>Authorization: Bearer &lt;key&gt;</code> on <code>POST /mcp</code> or{' '}
              <code>dscr mcp --token &lt;key&gt;</code>.
            </p>
          </div>
        )}

        {tokens.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-[11px] uppercase tracking-wider font-semibold dscr-muted">
              Issued &amp; Auto-Assigned Agent Keys ({tokens.length})
            </div>
            <div className="space-y-1.5">
              {tokens.map((tok) => (
                <div
                  key={tok.id}
                  className="flex flex-wrap items-center justify-between gap-2 p-2.5 rounded-lg bg-[var(--surface-alt)] border border-[var(--border)] text-xs"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <code className="font-semibold">{tok.principal_id}</code>
                      <span className="text-[10px] uppercase px-1.5 py-0.5 rounded bg-[var(--surface)] border border-[var(--border)]">
                        {tok.source}
                      </span>
                      {tok.revoked_at_ms && (
                        <span className="text-[10px] uppercase px-1.5 py-0.5 rounded bg-rose-500/20 text-rose-300 border border-rose-500/40">
                          revoked
                        </span>
                      )}
                    </div>
                    <div className="text-[11px] dscr-muted">
                      <code>{tok.token_prefix}</code>
                      {tok.label ? ` · ${tok.label}` : ''}
                    </div>
                  </div>
                  {!tok.revoked_at_ms && (
                    <button
                      onClick={() => void handleRevokeToken(tok.id)}
                      className="inline-flex items-center gap-1 px-2 py-1 rounded text-[11px] bg-rose-500/15 text-rose-300 border border-rose-500/35 hover:bg-rose-500/25 cursor-pointer"
                    >
                      <Trash2 className="w-3 h-3" /> Revoke
                    </button>
                  )}
                </div>
              ))}
            </div>
          </div>
        )}
      </section>
      )}

      {/* Policy Dry-Run Evaluator */}
      {sectionTab === 'evaluator' && (
      <section className="dscr-card p-4 space-y-3">
        <h3 className="text-sm font-semibold">Policy Dry-Run Evaluator</h3>
        <form onSubmit={runPolicyTest} className="grid grid-cols-1 md:grid-cols-12 gap-2">
          <input
            list="dscr-principal-suggestions"
            value={testPrincipal}
            onChange={(e) => setTestPrincipal(e.target.value)}
            className="md:col-span-3 text-xs px-3 py-2 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
            placeholder="agent:claude-code"
          />
          <input
            value={testCmd}
            onChange={(e) => setTestCmd(e.target.value)}
            className="md:col-span-7 text-xs px-3 py-2 rounded bg-[var(--surface-alt)] border border-[var(--border)] font-mono"
            placeholder="Command to test"
          />
          <button
            type="submit"
            className="md:col-span-2 text-xs px-3 py-2 rounded bg-[var(--accent)] text-slate-950 font-medium cursor-pointer"
          >
            Evaluate
          </button>
        </form>
        {testResult && (
          <div className="text-xs p-3 rounded bg-[var(--surface-alt)] border border-[var(--border)]">
            Effect: <strong className="uppercase">{testResult.effect}</strong> · Rule:{' '}
            <code>{testResult.matched_rule}</code> — {testResult.reason}
          </div>
        )}
      </section>
      )}
    </div>
  );
};
