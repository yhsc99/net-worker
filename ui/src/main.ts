import { createApp } from "vue";
import ElementPlus from "element-plus";
import zhCn from "element-plus/es/locale/lang/zh-cn";
import "element-plus/dist/index.css";
import App from "./App.vue";
import "./styles/theme.css";

// 页面内排序需要关闭 Tauri 拖放接管，这里拦截外部文件与链接拖入，避免 WebView 默认导航。
const BLOCKED_DRAG_TYPES = new Set(["Files", "text/uri-list"]);

function isBlockedExternalDrag(event: DragEvent): boolean {
  return Array.from(event.dataTransfer?.types ?? []).some((type) =>
    BLOCKED_DRAG_TYPES.has(type),
  );
}

window.addEventListener("dragover", (event) => {
  if (!isBlockedExternalDrag(event)) {
    return;
  }
  event.preventDefault();
  if (event.dataTransfer) {
    event.dataTransfer.dropEffect = "none";
  }
});

window.addEventListener("drop", (event) => {
  if (isBlockedExternalDrag(event)) {
    event.preventDefault();
  }
});

createApp(App).use(ElementPlus, { locale: zhCn }).mount("#app");
