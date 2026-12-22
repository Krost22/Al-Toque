package com.krostgames.altoque;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/**
 * Con «Mantener conectado», Al Toque vuelve después de encender el teléfono o de actualizarse. Android ya abrió el programa para
 * entregar este aviso; aquí es cuando deja empezar el servicio.
 */
public final class Wake extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        TransferService.again(context);
    }
}
