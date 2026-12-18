"use client";

import { Suspense, useEffect, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { setActiveTenantId } from "@/lib/api";
import { RemoteViewer } from "@/components/RemoteViewer";

function SessionContent() {
  const router = useRouter();
  const params = useSearchParams();
  const [authorized, setAuthorized] = useState(false);

  const deviceId = params.get("deviceId") || undefined;
  const rustdeskId = params.get("rustdeskId") || undefined;
  const displayName = params.get("name") || undefined;
  const tid = params.get("tid");

  useEffect(() => {
    const token = typeof window !== "undefined" ? localStorage.getItem("token") : null;
    if (!token) {
      router.replace("/login");
      return;
    }
    if (tid) {
      setActiveTenantId(tid);
    }
    const id = requestAnimationFrame(() => setAuthorized(true));
    return () => cancelAnimationFrame(id);
  }, [router, tid]);

  if (!authorized) {
    return (
      <div className="h-screen w-screen bg-slate-950 flex items-center justify-center">
        <div className="h-8 w-8 rounded-full border-2 border-blue-500 border-t-transparent animate-spin" />
      </div>
    );
  }

  return (
    <RemoteViewer
      deviceId={deviceId}
      rustdeskId={rustdeskId}
      displayName={displayName}
    />
  );
}

export default function SessionPage() {
  return (
    <Suspense
      fallback={
        <div className="h-screen w-screen bg-slate-950 flex items-center justify-center">
          <div className="h-8 w-8 rounded-full border-2 border-blue-500 border-t-transparent animate-spin" />
        </div>
      }
    >
      <SessionContent />
    </Suspense>
  );
}
