package com.krostgames.altoque;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** Los botones de los avisos, y lo que dice Android al instalar una versión nueva. */
public final class Answers extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        if (Updates.INSTALLED.equals(intent.getAction())) {
            Updates.answered(context, intent);
        } else {
            Notices.act(context, intent);
        }
    }
}
