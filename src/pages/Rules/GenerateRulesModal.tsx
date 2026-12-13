import {
  Alert,
  Anchor,
  Badge,
  Button,
  Checkbox,
  Group,
  Loader,
  NumberInput,
  Progress,
  ScrollArea,
  Select,
  Stack,
  Table,
  Text,
  TextInput,
} from "@mantine/core";
import { DatePickerInput } from "@mantine/dates";
import { useDebouncedValue } from "@mantine/hooks";
import {
  ExclamationTriangleIcon,
  SparklesIcon,
} from "@heroicons/react/24/outline";
import dayjs from "dayjs";
import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import { listen } from "../../api/bridge";

import { useAccounts } from "../../api/accounts";
import {
  generateRuleSuggestions,
  previewRuleGeneration,
  useClaudeStatus,
  type GenerateArgs,
} from "../../api/aiRules";
import { useCategories, useCreateCategory } from "../../api/categories";
import { useCreateRule } from "../../api/rules";
import { Modal } from "../../components/Modal";
import {
  useDateFormatString,
  useFormatDate,
} from "../../contexts/SettingsProvider";
import { formatAmount } from "../../utils/money";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";
import type {
  FlatSuggestion,
  GenerationPreview,
  RuleNode,
} from "../../types";
import { summarizeNode } from "./summary";

const VALID_KINDS = ["expense", "income", "transfer"];

type Range = [string | null, string | null];

/** Expand a flat AI suggestion into the recursive rule tree the engine uses. */
const toRuleNode = (s: FlatSuggestion): RuleNode => ({
  type: "group",
  operator: s.match_mode,
  children: s.conditions.map((c) => ({
    type: "comparison",
    field: c.field,
    op: c.op,
    value: c.value.trim(),
  })),
});

const defaultRange = (): Range => [
  dayjs().subtract(3, "month").format("YYYY-MM-DD"),
  dayjs().format("YYYY-MM-DD"),
];

export const GenerateRulesModal = ({
  opened,
  onClose,
}: {
  opened: boolean;
  onClose: () => void;
}) => {
  const status = useClaudeStatus();
  // No `= []` defaults: an empty array is indistinguishable from loading/errored.
  // `accounts` feeds the Account picker (gated inline below — disabled with a
  // placeholder until it resolves), and `categories` resolves names→ids when
  // creating rules (a silent `[]` would treat every category as new and
  // duplicate them, so `create` gates on `.data`).
  const accountsQuery = useAccounts();
  const categoriesQuery = useCategories();
  const createCategory = useCreateCategory();
  const createRule = useCreateRule();
  const dateFormat = useDateFormatString();
  const formatDate = useFormatDate();

  // Filter form (local; this is a modal, not a deep-linkable page).
  const [accountId, setAccountId] = useState<string | null>(null);
  const [range, setRange] = useState<Range>(defaultRange);
  const [search, setSearch] = useState("");
  const [uncategorizedOnly, setUncategorizedOnly] = useState(true);
  const [minMatches, setMinMatches] = useState(2);

  const [preview, setPreview] = useState<GenerationPreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);

  const [generating, setGenerating] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(
    null,
  );
  const [suggestions, setSuggestions] = useState<FlatSuggestion[] | null>(null);
  const [accepted, setAccepted] = useState<Set<number>>(new Set());
  const [applyExisting, setApplyExisting] = useState(true);
  const [creating, setCreating] = useState(false);

  // Reset everything each time the modal opens.
  const [wasOpen, setWasOpen] = useState(opened);
  if (wasOpen !== opened) {
    setWasOpen(opened);
    if (opened) {
      setAccountId(null);
      setRange(defaultRange());
      setSearch("");
      setUncategorizedOnly(true);
      setMinMatches(2);
      setPreview(null);
      setPreviewLoading(false);
      setGenerating(false);
      setProgress(null);
      setSuggestions(null);
      setAccepted(new Set());
      setApplyExisting(true);
      setCreating(false);
    }
  }

  const reviewing = suggestions !== null;

  const args: GenerateArgs = useMemo(
    () => ({
      accountId: accountId ? Number(accountId) : null,
      from: range[0],
      to: range[1],
      search: search.trim() || null,
      uncategorizedOnly,
    }),
    [accountId, range, search, uncategorizedOnly],
  );
  // Debounce so dragging the date range doesn't fire a query per change.
  const [debouncedArgs] = useDebouncedValue(args, 300);

  // Live preview of how many transactions a run would process.
  useEffect(() => {
    if (!opened || reviewing) return;
    let cancelled = false;
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setPreviewLoading(true);
    previewRuleGeneration(debouncedArgs)
      .then((p) => {
        if (!cancelled) setPreview(p);
      })
      .catch(() => {
        if (!cancelled) setPreview(null);
      })
      .finally(() => {
        if (!cancelled) setPreviewLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [opened, reviewing, debouncedArgs]);

  // Progress events emitted between batches by the backend.
  useEffect(() => {
    if (!opened) return;
    let unlisten: (() => void) | undefined;
    void listen<{ done: number; total: number }>("ai_rules_progress", (e) =>
      setProgress(e.payload),
    ).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [opened]);

  const accountItems = accountsQuery.data
    ? [
        { value: "all", label: "All accounts" },
        ...accountsQuery.data.map((a) => ({
          value: String(a.id),
          label: a.name,
        })),
      ]
    : [];

  const runGenerate = async () => {
    setGenerating(true);
    setProgress(null);
    try {
      const result = await generateRuleSuggestions({ ...args, minMatches });
      setSuggestions(result);
      setAccepted(new Set(result.map((_, i) => i)));
    } catch (e) {
      showErrorNotification(String(e), "Couldn't generate rules");
    } finally {
      setGenerating(false);
    }
  };

  const toggle = (i: number) =>
    setAccepted((prev) => {
      const next = new Set(prev);
      if (next.has(i)) next.delete(i);
      else next.add(i);
      return next;
    });

  const create = async () => {
    if (!suggestions) return;
    const chosen = suggestions.filter((_, i) => accepted.has(i));
    if (chosen.length === 0) return;
    // Read `.data` only once proven present — acting on a loading/errored `[]`
    // would miss every existing category and duplicate them all.
    if (!categoriesQuery.data) {
      showErrorNotification(
        "Categories haven't loaded yet. Try again in a moment.",
        "Couldn't create rules",
      );
      return;
    }
    setCreating(true);
    try {
      // Resolve categories case-insensitively, creating new ones once each.
      const idByName = new Map<string, number>(
        categoriesQuery.data.map((c) => [c.name.trim().toLowerCase(), c.id]),
      );
      let created = 0;
      for (const s of chosen) {
        const key = s.category_name.trim().toLowerCase();
        let catId = idByName.get(key);
        if (catId === undefined) {
          const kind = VALID_KINDS.includes(s.category_kind)
            ? s.category_kind
            : "expense";
          const cat = await createCategory.mutateAsync({
            name: s.category_name.trim(),
            kind,
            group_id: null,
          });
          catId = cat.id;
          idByName.set(key, catId);
        }
        await createRule.mutateAsync({
          fields: {
            name: s.name.trim() || s.category_name.trim(),
            category_id: catId,
            tree: toRuleNode(s),
            enabled: true,
          },
          // false = apply to uncategorised existing rows; null = don't apply.
          applyToExisting: applyExisting ? false : null,
        });
        created += 1;
      }
      showSuccessNotification(
        `Created ${created} rule${created === 1 ? "" : "s"}. Undo to revert.`,
        "Rules generated",
      );
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't create rules");
    } finally {
      setCreating(false);
    }
  };

  const notInstalled = !status.isPending && !status.data?.installed;
  const total = preview?.total ?? 0;

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title="Generate rules with AI"
      onAccept={() => {
        if (notInstalled) return;
        if (reviewing) void create();
        else if (!generating && !previewLoading && total > 0) void runGenerate();
      }}
    >
      <Stack>
        {notInstalled ? (
          <Alert
            color="orange"
            icon={<ExclamationTriangleIcon width={18} />}
            title="No Anthropic API key"
          >
            AI rule generation needs an Anthropic API key. Add one in{" "}
            <Anchor component={Link} to="/settings" onClick={onClose}>
              Settings
            </Anchor>
            , then try again.
          </Alert>
        ) : !reviewing ? (
          <>
            <Text size="sm" c="dimmed">
              Claude reads your transactions' descriptions and proposes
              categorisation rules. Transactions already covered by a rule are
              skipped automatically.
            </Text>
            <Group grow align="flex-start">
              <Select
                label="Account"
                data={accountItems}
                value={accountId ?? "all"}
                onChange={(v) => setAccountId(v === "all" ? null : v)}
                allowDeselect={false}
                // Gate only this control: disabled + explanatory placeholder
                // while the account list is unresolved, so an empty dropdown
                // never reads as "you have no accounts".
                disabled={!accountsQuery.data}
                placeholder={
                  accountsQuery.isLoadingError
                    ? "Couldn't load accounts"
                    : !accountsQuery.data
                      ? "Loading…"
                      : undefined
                }
              />
              <DatePickerInput
                type="range"
                label="Date range"
                valueFormat={dateFormat}
                value={range}
                onChange={(r) => setRange(r as Range)}
                clearable
                allowSingleDateInRange
              />
            </Group>
            <TextInput
              label="Description contains"
              placeholder="Optional"
              value={search}
              onChange={(e) => setSearch(e.currentTarget.value)}
            />
            <Checkbox
              checked={uncategorizedOnly}
              onChange={(e) => setUncategorizedOnly(e.currentTarget.checked)}
              label="Only run through uncategorised transactions"
            />
            <NumberInput
              label="Minimum matching transactions per rule"
              description="Filters out one-offs — a suggested rule is only kept when it matches at least this many of your transactions."
              min={1}
              step={1}
              clampBehavior="strict"
              value={minMatches}
              onChange={(v) =>
                setMinMatches(typeof v === "number" ? v : Number(v) || 1)
              }
              w={340}
            />

            <Stack gap={4}>
              <Group gap="xs">
                {previewLoading && <Loader size="xs" />}
                <Text size="sm" fw={500}>
                  {previewLoading
                    ? "Counting transactions…"
                    : `${total} transaction${total === 1 ? "" : "s"} will be analysed`}
                </Text>
              </Group>
              {preview && preview.sample.length > 0 && (
                <ScrollArea.Autosize mah={240}>
                  <Table stickyHeader>
                    <Table.Thead>
                      <Table.Tr>
                        <Table.Th>Date</Table.Th>
                        <Table.Th>Description</Table.Th>
                        <Table.Th ta="right">Amount</Table.Th>
                      </Table.Tr>
                    </Table.Thead>
                    <Table.Tbody>
                      {preview.sample.map((t) => (
                        <Table.Tr key={t.id}>
                          <Table.Td>
                            <Text size="sm">{formatDate(t.date)}</Text>
                          </Table.Td>
                          <Table.Td>
                            <Text size="sm">{t.description ?? ""}</Text>
                          </Table.Td>
                          <Table.Td ta="right">
                            <Text size="sm">{formatAmount(t.amount)}</Text>
                          </Table.Td>
                        </Table.Tr>
                      ))}
                    </Table.Tbody>
                  </Table>
                </ScrollArea.Autosize>
              )}
              {preview && total > preview.sample.length && (
                <Text size="xs" c="dimmed">
                  Showing the most recent {preview.sample.length} of {total}.
                </Text>
              )}
            </Stack>

            {generating && (
              <Stack gap={4}>
                <Group gap="xs">
                  <Loader size="sm" />
                  <Text size="sm" c="dimmed">
                    Analysing transactions…
                    {progress && progress.total > 1
                      ? ` (batch ${Math.min(progress.done + 1, progress.total)} of ${progress.total})`
                      : ""}
                  </Text>
                </Group>
                {progress && progress.total > 1 && (
                  <Progress
                    value={(progress.done / progress.total) * 100}
                    size="sm"
                  />
                )}
              </Stack>
            )}

            <Group justify="flex-end">
              <Button variant="default" onClick={onClose}>
                Cancel
              </Button>
              <Button
                leftSection={<SparklesIcon width={16} />}
                loading={generating}
                disabled={previewLoading || total === 0}
                onClick={() => void runGenerate()}
              >
                Generate
              </Button>
            </Group>
          </>
        ) : suggestions.length === 0 ? (
          <>
            <Text size="sm" c="dimmed">
              No new rules to suggest — every matching transaction is already
              covered by a rule, or there was nothing to categorise.
            </Text>
            <Group justify="flex-end">
              <Button variant="default" onClick={() => setSuggestions(null)}>
                Back
              </Button>
              <Button onClick={onClose}>Done</Button>
            </Group>
          </>
        ) : (
          <>
            <Text size="sm">
              {suggestions.length} suggestion
              {suggestions.length === 1 ? "" : "s"}. Review and pick the ones to
              create.
            </Text>
            <ScrollArea.Autosize mah={360}>
              <Table stickyHeader highlightOnHover>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={36} />
                    <Table.Th>Rule</Table.Th>
                    <Table.Th>Matches</Table.Th>
                    <Table.Th>Category</Table.Th>
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {suggestions.map((s, i) => (
                    <Table.Tr key={i}>
                      <Table.Td>
                        <Checkbox
                          checked={accepted.has(i)}
                          onChange={() => toggle(i)}
                          aria-label={`Accept ${s.name}`}
                        />
                      </Table.Td>
                      <Table.Td>
                        <Text size="sm" fw={500}>
                          {s.name}
                        </Text>
                      </Table.Td>
                      <Table.Td>
                        <Text size="sm" c="dimmed">
                          {summarizeNode(toRuleNode(s))}
                        </Text>
                      </Table.Td>
                      <Table.Td>
                        <Badge
                          variant="light"
                          color={s.is_new_category ? "orange" : "grape"}
                        >
                          {s.category_name}
                          {s.is_new_category ? " (new)" : ""}
                        </Badge>
                      </Table.Td>
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </ScrollArea.Autosize>

            <Checkbox
              checked={applyExisting}
              onChange={(e) => setApplyExisting(e.currentTarget.checked)}
              label="Also categorise existing uncategorised transactions"
            />

            <Group justify="flex-end">
              <Button variant="default" onClick={() => setSuggestions(null)}>
                Back
              </Button>
              <Button
                loading={creating}
                disabled={accepted.size === 0}
                onClick={() => void create()}
              >
                Create {accepted.size || ""} rule{accepted.size === 1 ? "" : "s"}
              </Button>
            </Group>
          </>
        )}
      </Stack>
    </Modal>
  );
};
