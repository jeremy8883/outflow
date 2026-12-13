import {
  createBrowserRouter,
  Navigate,
  RouterProvider,
} from "react-router";

import { AppLayout } from "./containers/AppLayout";
import { TransactionsPage } from "./pages/Transactions";
import { CategoriesPage } from "./pages/Categories";
import { RulesPage } from "./pages/Rules";
import { ReportsPage } from "./pages/Reports";
import { SettingsPage } from "./pages/Settings";

const router = createBrowserRouter([
  {
    element: <AppLayout />,
    children: [
      { index: true, element: <Navigate to="/transactions" replace /> },
      { path: "transactions", element: <TransactionsPage /> },
      { path: "categories", element: <CategoriesPage /> },
      { path: "rules", element: <RulesPage /> },
      { path: "reports", element: <ReportsPage /> },
      { path: "settings", element: <SettingsPage /> },
    ],
  },
]);

const App = () => <RouterProvider router={router} />;

export default App;
