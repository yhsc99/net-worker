/**
 * 轻量视图路由。
 *
 * v1 不引入路由库，用响应式当前视图切换工作区 / 协议包 / 设置。
 */
import { ref } from "vue";

export type AppView = "workspace" | "packs" | "settings";

export const VIEW_LABELS: Record<AppView, string> = {
  workspace: "工作区",
  packs: "协议包",
  settings: "设置",
};

const currentView = ref<AppView>("workspace");

/** 路由状态；组件可多次调用。 */
export function useRouter() {
  function navigate(view: AppView): void {
    currentView.value = view;
  }

  return {
    currentView,
    navigate,
  };
}
