import {
  Alert,
  Anchor,
  Badge,
  Button,
  Checkbox,
  Group,
  Loader,
  Progress,
  ScrollArea,
  Select,
  Stack,
  Switch,
  Table,
  Text,
  Textarea,
} from "@mantine/core";
import {
  ExclamationTriangleIcon,
  SparklesIcon,
} from "@heroicons/react/24/outline";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { listen } from "../../api/bridge";
import { useRangeSelection } from "../../hooks/useRangeSelection";

import {
  suggestCategories,
  useCategorizeTransactions,
  CLAUDE_MODELS,
  DEFAULT_CLAUDE_MODEL,
  type ClaudeModel,
  type CategoryAssignment,
  type SuggestArgs,
} from "../../api/aiCategorize";
import { useClaudeStatus } from "../../api/aiRules";
import { useCategories, useCreateCategory } from "../../api/categories";
import { Modal } from "../../components/Modal";
import {
  showErrorNotification,
  showSuccessNotification,
} from "../../utils/notifications";
import { formatAmount } from "../../utils/money";
import type { CategorySuggestion } from "../../types";

const VALID_KINDS = ["expense", "income", "transfer"];

export const CategorizeModal = ({
  opened,
  onClose,
  transactionIds,
  currencyForTx,
}: {
  opened: boolean;
  onClose: () => void;
  /** The transactions the user checked in the grid. These exact rows are
   *  categorised — there's no filtering here (that selection already happened
   *  on the page). */
  transactionIds: number[];
  /** Currency of a transaction's account, so suggestion amounts format at the
   *  right decimal scale (8 for crypto rows). Undefined → 2 decimals. */
  currencyForTx?: (id: number) => string | undefined;
}) => {
  const status = useClaudeStatus();
  // No `= []` default: this list resolves category names→ids when applying, and
  // an empty array is indistinguishable from loading/errored. A silent `[]`
  // here would treat every category as new and create duplicates, so `apply`
  // gates on `.data` being present rather than acting on an empty list.
  const categoriesQuery = useCategories();
  const createCategory = useCreateCategory();
  const categorize = useCategorizeTransactions();

  // Config form (local; this is a modal, not a deep-linkable page).
  const [context, setContext] = useState("");
  const [model, setModel] = useState<ClaudeModel>(DEFAULT_CLAUDE_MODEL);
  const [matchIndividually, setMatchIndividually] = useState(false);
  // Opt-in: also ask the model for a note per line, driven by the user's own
  // instructions. Off by default — most runs don't want it.
  const [updateNotes, setUpdateNotes] = useState(false);
  const [notesInstructions, setNotesInstructions] = useState("");

  const [generating, setGenerating] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(
    null,
  );
  const [suggestions, setSuggestions] = useState<CategorySuggestion[] | null>(
    null,
  );
  // Which suggestions the user has accepted (by index), with shift-click range
  // selection. `accepted` aliases the hook's set for the readers below.
  const selection = useRangeSelection();
  const accepted = selection.selected;
  // Mantine's Checkbox onChange doesn't carry the shift modifier, so capture it
  // from the click that precedes it (same trick as the transactions grid).
  const shiftRef = useRef(false);
  const [applying, setApplying] = useState(false);

  // Reset everything each time it opens (the selected ids come in via props).
  const [wasOpen, setWasOpen] = useState(opened);
  if (wasOpen !== opened) {
    setWasOpen(opened);
    if (opened) {
      setContext("");
      setModel(DEFAULT_CLAUDE_MODEL);
      setMatchIndividually(false);
      setUpdateNotes(false);
      setNotesInstructions("");
      setGenerating(false);
      setProgress(null);
      setSuggestions(null);
      selection.clear();
      setApplying(false);
    }
  }

  const reviewing = suggestions !== null;
  const selectedCount = transactionIds.length;

  const args: SuggestArgs = useMemo(
    () => ({
      transactionIds,
      context: context.trim() || null,
      model,
      matchIndividually,
      updateNotes,
      notesInstructions: updateNotes ? notesInstructions.trim() || null : null,
    }),
    [
      transactionIds,
      context,
      model,
      matchIndividually,
      updateNotes,
      notesInstructions,
    ],
  );

  // Progress events emitted between batches by the backend.
  useEffect(() => {
    if (!opened) return;
    let unlisten: (() => void) | undefined;
    void listen<{ done: number; total: number }>("ai_categorize_progress", (e) =>
      setProgress(e.payload),
    ).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [opened]);

  const runGenerate = async () => {
    setGenerating(true);
    setProgress(null);
    try {
      const result = await suggestCategories(args);
      setSuggestions(result);
      // Everything accepted by default; the user unticks what they don't want.
      selection.selectAll(result.map((_, i) => i));
    } catch (e) {
      showErrorNotification(String(e), "Couldn't suggest categories");
    } finally {
      setGenerating(false);
    }
  };

  // Transactions covered by the currently-accepted suggestions.
  const acceptedTxnCount = useMemo(() => {
    if (!suggestions) return 0;
    let n = 0;
    suggestions.forEach((s, i) => {
      if (accepted.has(i)) n += s.transaction_ids.length;
    });
    return n;
  }, [suggestions, accepted]);

  const suggestionCount = suggestions?.length ?? 0;
  const allAccepted = suggestionCount > 0 && accepted.size === suggestionCount;
  const showNotesColumn = suggestions?.some((s) => !!s.notes) ?? false;
  // In individual-match mode each suggestion is a single transaction, so its
  // amount is meaningful context. Grouped suggestions span many rows (varying
  // amounts), so we don't show a per-row amount there.
  const showAmountColumn = matchIndividually;
  const toggleSelectAll = () => {
    if (allAccepted) selection.clear();
    else selection.selectAll((suggestions ?? []).map((_, i) => i));
  };

  const apply = async () => {
    if (!suggestions) return;
    const chosen = suggestions.filter((_, i) => accepted.has(i));
    if (chosen.length === 0) return;
    // Read `.data` only once proven present — acting on a loading/errored `[]`
    // would miss every existing category and duplicate them all.
    if (!categoriesQuery.data) {
      showErrorNotification(
        "Categories haven't loaded yet. Try again in a moment.",
        "Couldn't categorise transactions",
      );
      return;
    }
    setApplying(true);
    try {
      // Resolve categories case-insensitively, creating new ones once each.
      const idByName = new Map<string, number>(
        categoriesQuery.data.map((c) => [c.name.trim().toLowerCase(), c.id]),
      );
      const assignments: CategoryAssignment[] = [];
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
        for (const id of s.transaction_ids) {
          assignments.push({
            transaction_id: id,
            category_id: catId,
            // Only set notes when the model returned one for this suggestion;
            // otherwise leave the existing note untouched.
            notes: s.notes ?? undefined,
          });
        }
      }
      const count = await categorize.mutateAsync(assignments);
      showSuccessNotification(
        `Categorised ${count} transaction${count === 1 ? "" : "s"}. Undo to revert.`,
        "Transactions categorised",
      );
      onClose();
    } catch (e) {
      showErrorNotification(String(e), "Couldn't categorise transactions");
    } finally {
      setApplying(false);
    }
  };

  const notInstalled = !status.isPending && !status.data?.installed;

  return (
    <Modal
      opened={opened}
      onClose={onClose}
      title="Categorise with AI"
      onAccept={() => {
        if (notInstalled) return;
        if (reviewing) void apply();
        else if (!generating && selectedCount > 0) void runGenerate();
      }}
    >
      <Stack>
        {notInstalled ? (
          <Alert
            color="orange"
            icon={<ExclamationTriangleIcon width={18} />}
            title="No Anthropic API key"
          >
            AI categorisation needs an Anthropic API key. Add one in{" "}
            <Anchor component={Link} to="/settings" onClick={onClose}>
              Settings
            </Anchor>
            , then try again.
          </Alert>
        ) : !reviewing ? (
          <>
            <Text size="sm" c="dimmed">
              Claude reads the descriptions of the{" "}
              {selectedCount} selected transaction
              {selectedCount === 1 ? "" : "s"} and picks a category for each.
            </Text>
            <Alert color="blue" variant="light">
              This is a one-off pass. To categorise the same merchants
              automatically on future imports,{" "}
              <Anchor component={Link} to="/rules" onClick={onClose}>
                generate rules
              </Anchor>{" "}
              instead.
            </Alert>

            <Select
              label="Model"
              description="Stronger models categorise harder cases more accurately, but cost more per run."
              data={CLAUDE_MODELS}
              value={model}
              onChange={(v) => setModel((v as ClaudeModel) ?? DEFAULT_CLAUDE_MODEL)}
              allowDeselect={false}
            />
            <Textarea
              label="Additional context"
              description="Optional. Paste reference records (e.g. an exported PayPal statement) so Claude can match cryptic descriptions to the real merchants."
              value={context}
              onChange={(e) => setContext(e.currentTarget.value)}
              autosize
              minRows={3}
              maxRows={10}
            />
            <Switch
              label="Match each transaction individually"
              description="Categorise every transaction on its own (with its date and amount) instead of grouping by merchant. Needed when one description — like PayPal — hides many different merchants. Slower and costs more per run."
              checked={matchIndividually}
              onChange={(e) => setMatchIndividually(e.currentTarget.checked)}
            />
            <Switch
              label="Also suggest notes"
              description="In addition to a category, let the AI propose a note for each line, following your instructions below. Off by default — most runs don't need it."
              checked={updateNotes}
              onChange={(e) => setUpdateNotes(e.currentTarget.checked)}
            />
            {updateNotes && (
              <Textarea
                label="Notes instructions"
                description="Tell Claude how to fill the note for each line — e.g. paste your expense report above as context and say 'use the matching line's file name as the note'."
                placeholder="How should Claude write each note?"
                value={notesInstructions}
                onChange={(e) => setNotesInstructions(e.currentTarget.value)}
                autosize
                minRows={2}
                maxRows={8}
              />
            )}

            {generating && (
              <Stack gap={4}>
                <Group gap="xs">
                  <Loader size="sm" />
                  <Text size="sm" c="dimmed">
                    Categorising transactions…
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
                disabled={selectedCount === 0}
                onClick={() => void runGenerate()}
              >
                Categorise {selectedCount} transaction
                {selectedCount === 1 ? "" : "s"}
              </Button>
            </Group>
          </>
        ) : suggestions.length === 0 ? (
          <>
            <Text size="sm" c="dimmed">
              Nothing to categorise — Claude couldn't confidently place any of
              the selected transactions.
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
            <Group justify="space-between">
              <Text size="sm">
                {suggestions.length} suggestion
                {suggestions.length === 1 ? "" : "s"}. Review and pick the ones to
                apply.
              </Text>
              <Button variant="subtle" size="compact-sm" onClick={toggleSelectAll}>
                {allAccepted ? "Unselect all" : "Select all"}
              </Button>
            </Group>
            <ScrollArea.Autosize mah={360}>
              <Table stickyHeader highlightOnHover>
                <Table.Thead>
                  <Table.Tr>
                    <Table.Th w={36}>
                      <Checkbox
                        checked={allAccepted}
                        indeterminate={accepted.size > 0 && !allAccepted}
                        onChange={toggleSelectAll}
                        aria-label="Select all suggestions"
                      />
                    </Table.Th>
                    <Table.Th>Description</Table.Th>
                    {showAmountColumn && <Table.Th ta="right">Amount</Table.Th>}
                    <Table.Th ta="right">Matches</Table.Th>
                    <Table.Th>Category</Table.Th>
                    {showNotesColumn && <Table.Th>Notes</Table.Th>}
                  </Table.Tr>
                </Table.Thead>
                <Table.Tbody>
                  {suggestions.map((s, i) => (
                    <Table.Tr key={i}>
                      <Table.Td>
                        <Checkbox
                          checked={accepted.has(i)}
                          // Capture shift from the click that precedes onChange so
                          // shift-clicking selects the range from the last click.
                          onClick={(e) => {
                            shiftRef.current = e.shiftKey;
                          }}
                          onChange={() => selection.toggle(i, shiftRef.current)}
                          aria-label={`Accept ${s.example}`}
                        />
                      </Table.Td>
                      <Table.Td>
                        <Text size="sm">{s.example}</Text>
                      </Table.Td>
                      {showAmountColumn && (
                        <Table.Td ta="right">
                          <Text size="sm" style={{ fontVariantNumeric: "tabular-nums" }}>
                            {formatAmount(
                              s.amount,
                              currencyForTx?.(s.transaction_ids[0]),
                            )}
                          </Text>
                        </Table.Td>
                      )}
                      <Table.Td ta="right">
                        <Text size="sm" c="dimmed">
                          {s.transaction_ids.length}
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
                      {showNotesColumn && (
                        <Table.Td>
                          <Text size="sm" c="dimmed">
                            {s.notes ?? ""}
                          </Text>
                        </Table.Td>
                      )}
                    </Table.Tr>
                  ))}
                </Table.Tbody>
              </Table>
            </ScrollArea.Autosize>

            <Group justify="flex-end">
              <Button variant="default" onClick={() => setSuggestions(null)}>
                Back
              </Button>
              <Button
                loading={applying}
                disabled={accepted.size === 0}
                onClick={() => void apply()}
              >
                Categorise {acceptedTxnCount || ""} transaction
                {acceptedTxnCount === 1 ? "" : "s"}
              </Button>
            </Group>
          </>
        )}
      </Stack>
    </Modal>
  );
};
