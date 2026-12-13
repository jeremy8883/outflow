import { Button, Group, Stack, Table, Text, Title } from "@mantine/core";
import {
  PencilSquareIcon,
  PlusIcon,
  TrashIcon,
} from "@heroicons/react/24/outline";
import { useState } from "react";

import { IconButton } from "../../components/IconButton";

import {
  useCategories,
  useCreateCategory,
  useDeleteCategory,
  useUpdateCategory,
} from "../../api/categories";
import {
  useCategoryGroups,
  useCreateCategoryGroup,
  useDeleteCategoryGroup,
  useUpdateCategoryGroup,
} from "../../api/categoryGroups";
import { CategoryFormModal } from "../../components/CategoryFormModal";
import { CategoryGroupFormModal } from "../../components/CategoryGroupFormModal";
import { ConfirmDeleteModal } from "../../components/ConfirmDeleteModal";
import { ErrorScreen } from "../../components/ErrorScreen";
import { LoadingScreen } from "../../components/LoadingScreen";
import type {
  Category,
  CategoryFields,
  CategoryGroup,
  CategoryGroupFields,
} from "../../types";
import { CategoriesFilters } from "./CategoriesFilters";
import {
  UNGROUPED,
  isCategoriesFilterActive,
  useCategoriesFilter,
} from "./categoriesFilters";

type Section = {
  group: CategoryGroup | null;
  categories: Category[];
};

/** Bucket the (non-system) categories under their group, honouring the active
 *  filter. Plain function (not a hook) so it runs only after the page's reads
 *  have resolved — never over a defaulted empty array. */
const buildSections = (
  categories: Category[],
  groups: CategoryGroup[],
  filter: ReturnType<typeof useCategoriesFilter>,
  filterActive: boolean,
): Section[] => {
  const term = filter.search.trim().toLowerCase();
  const matches = (c: Category): boolean => {
    if (term && !c.name.toLowerCase().includes(term)) return false;
    if (filter.kind && c.kind !== filter.kind) return false;
    if (filter.group === UNGROUPED) {
      if (c.group_id != null) return false;
    } else if (filter.group && c.group_id !== Number(filter.group)) {
      return false;
    }
    return true;
  };

  const byGroup = new Map<number | null, Category[]>();
  for (const c of categories) {
    // App-owned categories (e.g. "Correction") aren't user-managed.
    if (c.system) continue;
    if (!matches(c)) continue;
    const key = c.group_id ?? null;
    const list = byGroup.get(key) ?? [];
    list.push(c);
    byGroup.set(key, list);
  }
  const grouped: Section[] = groups
    .map((g) => ({ group: g, categories: byGroup.get(g.id) ?? [] }))
    // With a filter on, an empty group is noise; with none, the empty group
    // still wants its "add a category here" affordance, so keep it.
    .filter((s) => !filterActive || s.categories.length > 0);
  const ungrouped = byGroup.get(null) ?? [];
  if (ungrouped.length > 0) {
    grouped.push({ group: null, categories: ungrouped });
  }
  return grouped;
};

export const CategoriesPage = () => {
  // No `= []` defaults: an empty array can't be told apart from loading/errored.
  // Both reads gate the page — without groups, grouped categories silently
  // vanish from `sections` — so `.data` is read only after the gates below.
  const categoriesQuery = useCategories();
  const groupsQuery = useCategoryGroups();

  const filter = useCategoriesFilter();
  const filterActive = isCategoriesFilterActive(filter);

  const [categoryFormOpen, setCategoryFormOpen] = useState(false);
  const [editingCategory, setEditingCategory] = useState<Category | undefined>();
  const [deletingCategory, setDeletingCategory] = useState<Category | undefined>();

  const [groupFormOpen, setGroupFormOpen] = useState(false);
  const [editingGroup, setEditingGroup] = useState<CategoryGroup | undefined>();
  const [deletingGroup, setDeletingGroup] = useState<CategoryGroup | undefined>();

  const createCategory = useCreateCategory();
  const updateCategory = useUpdateCategory();
  const deleteCategory = useDeleteCategory();

  const createGroup = useCreateCategoryGroup();
  const updateGroup = useUpdateCategoryGroup();
  const deleteGroup = useDeleteCategoryGroup();

  // isLoadingError (not isError): a failed *background* refetch keeps the cached
  // view and toasts instead (see main.tsx's QueryCache.onError). Only a cold
  // failure blocks the page.
  if (categoriesQuery.isLoadingError || groupsQuery.isLoadingError) {
    return (
      <ErrorScreen
        error={categoriesQuery.error ?? groupsQuery.error}
        title="Couldn't load your categories"
        onRetry={() => {
          void categoriesQuery.refetch();
          void groupsQuery.refetch();
        }}
      />
    );
  }
  if (!categoriesQuery.data || !groupsQuery.data) {
    return <LoadingScreen />;
  }
  const categories = categoriesQuery.data;
  const groups = groupsQuery.data;
  const sections = buildSections(categories, groups, filter, filterActive);

  const handleCategorySubmit = async (fields: CategoryFields) => {
    if (editingCategory) {
      await updateCategory.mutateAsync({ id: editingCategory.id, fields });
    } else {
      await createCategory.mutateAsync(fields);
    }
  };

  const handleGroupSubmit = async (fields: CategoryGroupFields) => {
    if (editingGroup) {
      await updateGroup.mutateAsync({ id: editingGroup.id, fields });
    } else {
      await createGroup.mutateAsync(fields);
    }
  };

  const handleDeleteCategory = async () => {
    if (!deletingCategory) return;
    await deleteCategory.mutateAsync(deletingCategory.id);
  };

  const handleDeleteGroup = async () => {
    if (!deletingGroup) return;
    await deleteGroup.mutateAsync(deletingGroup.id);
  };

  return (
    <Stack>
      <Group justify="space-between">
        <div>
          <Title order={3}>Categories</Title>
          <Text size="sm" c="dimmed">
            Organise the categories you assign to transactions.
          </Text>
        </div>
        <Group gap="xs">
          <Button
            variant="default"
            leftSection={<PlusIcon style={{ width: 16, height: 16 }} />}
            onClick={() => {
              setEditingGroup(undefined);
              setGroupFormOpen(true);
            }}
          >
            Add group
          </Button>
          <Button
            leftSection={<PlusIcon style={{ width: 16, height: 16 }} />}
            onClick={() => {
              setEditingCategory(undefined);
              setCategoryFormOpen(true);
            }}
          >
            Add category
          </Button>
        </Group>
      </Group>

      {categories.length === 0 && groups.length === 0 ? (
        <Text c="dimmed">No categories yet.</Text>
      ) : (
        <>
          <CategoriesFilters groups={groups} />
          {sections.length === 0 ? (
            <Text c="dimmed">No categories match your filters.</Text>
          ) : (
            <Stack gap="lg">
              {sections.map((s) => (
            <Stack gap={4} key={s.group?.id ?? "ungrouped"}>
              <Group justify="space-between" wrap="nowrap">
                <Text fw={600}>{s.group?.name ?? "Ungrouped"}</Text>
                {s.group && (
                  <Group gap={2} wrap="nowrap">
                    <IconButton
                      size="sm"
                      label={`Edit ${s.group.name}`}
                      onClick={() => {
                        setEditingGroup(s.group ?? undefined);
                        setGroupFormOpen(true);
                      }}
                    >
                      <PencilSquareIcon style={{ width: 16, height: 16 }} />
                    </IconButton>
                    <IconButton
                      size="sm"
                      color="red"
                      label={`Delete ${s.group.name}`}
                      onClick={() => setDeletingGroup(s.group ?? undefined)}
                    >
                      <TrashIcon style={{ width: 16, height: 16 }} />
                    </IconButton>
                  </Group>
                )}
              </Group>
              {s.categories.length === 0 ? (
                <Text size="sm" c="dimmed" pl="sm">
                  No categories in this group.
                </Text>
              ) : (
                <Table highlightOnHover>
                  <Table.Tbody>
                    {s.categories.map((c) => (
                      <Table.Tr key={c.id}>
                        <Table.Td>{c.name}</Table.Td>
                        <Table.Td>
                          <Text size="sm" c="dimmed" tt="capitalize">
                            {c.kind.replace(/_/g, " ")}
                          </Text>
                        </Table.Td>
                        <Table.Td>
                          <Group gap={2} justify="flex-end" wrap="nowrap">
                            <IconButton
                              size="sm"
                              label={`Edit ${c.name}`}
                              onClick={() => {
                                setEditingCategory(c);
                                setCategoryFormOpen(true);
                              }}
                            >
                              <PencilSquareIcon style={{ width: 16, height: 16 }} />
                            </IconButton>
                            <IconButton
                              size="sm"
                              color="red"
                              label={`Delete ${c.name}`}
                              onClick={() => setDeletingCategory(c)}
                            >
                              <TrashIcon style={{ width: 16, height: 16 }} />
                            </IconButton>
                          </Group>
                        </Table.Td>
                      </Table.Tr>
                    ))}
                  </Table.Tbody>
                </Table>
              )}
                  </Stack>
                ))}
              </Stack>
            )}
        </>
      )}

      <CategoryFormModal
        opened={categoryFormOpen}
        onClose={() => setCategoryFormOpen(false)}
        onSubmit={handleCategorySubmit}
        initial={editingCategory}
      />

      <CategoryGroupFormModal
        opened={groupFormOpen}
        onClose={() => setGroupFormOpen(false)}
        onSubmit={handleGroupSubmit}
        initial={editingGroup}
      />

      <ConfirmDeleteModal
        opened={!!deletingCategory}
        onClose={() => setDeletingCategory(undefined)}
        onConfirm={handleDeleteCategory}
        title="Delete category?"
        message={`Delete "${deletingCategory?.name ?? ""}"?`}
        detail="Linked transactions will be uncategorized. You can undo this."
      />

      <ConfirmDeleteModal
        opened={!!deletingGroup}
        onClose={() => setDeletingGroup(undefined)}
        onConfirm={handleDeleteGroup}
        title="Delete group?"
        message={`Delete "${deletingGroup?.name ?? ""}"?`}
        detail="Categories in this group will be ungrouped. You can undo this."
      />
    </Stack>
  );
};
