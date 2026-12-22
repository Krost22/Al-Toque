package com.krostgames.altoque;

import android.app.Application;
import android.content.res.Configuration;

public final class App extends Application {
    @Override
    public void onCreate() {
        super.onCreate();
        Core.begin(this);
    }

    @Override
    public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        Core.say("language", "tag", Core.language(this));
    }
}
