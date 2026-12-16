package com.riseon.cockdex.rust;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.Handler;
import android.os.Looper;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Set;

/** One debounced route monitor shared by the Activity and optional foreground service. */
final class NetworkChanges {
 private static final Handler main=new Handler(Looper.getMainLooper());
 private static final Set<Object> owners=Collections.newSetFromMap(new IdentityHashMap<Object,Boolean>());
 private static ConnectivityManager manager;
 private static ConnectivityManager.NetworkCallback callback;
 private static int generation;
 private static final Runnable notify=()->{if(callback==null)return;
  try{MainActivity.networkChanged();}catch(UnsatisfiedLinkError ignored){}
  for(Object owner:owners)if(owner instanceof MainActivity)((MainActivity)owner).routeChanged();};
 private NetworkChanges(){}
 // Both Android lifecycle owners call these methods on the main thread.
 static void start(Context context,Object owner){
  owners.add(owner);
  if(callback!=null)return;
  manager=(ConnectivityManager)context.getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
  if(manager==null)return;
  final int run=++generation;
  callback=new ConnectivityManager.NetworkCallback(){
   private Network network;
   private String links;
   private String capabilities="";
   @Override public void onAvailable(Network value){main.post(()->{if(run!=generation)return;network=value;links=null;capabilities="";changed(run);});}
   @Override public void onLost(Network value){main.post(()->{if(run!=generation)return;if(value.equals(network)){network=null;links=null;capabilities="";}changed(run);});}
   @Override public void onLinkPropertiesChanged(Network value,LinkProperties properties){
    String snapshot=properties.toString();
    main.post(()->{if(run!=generation)return;if(!value.equals(network)||!snapshot.equals(links)){network=value;links=snapshot;changed(run);}});
   }
   @Override public void onCapabilitiesChanged(Network value,NetworkCapabilities properties){
    // Ignore changing bandwidth estimates; validation and transport changes can make a route usable again.
    String next=properties.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)+":"
     +properties.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)+":"
     +properties.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)+":"
     +properties.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)+":"
     +properties.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)+":"
     +properties.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)+":"
     +properties.hasTransport(NetworkCapabilities.TRANSPORT_VPN);
    main.post(()->{if(run!=generation)return;if(!value.equals(network)||!next.equals(capabilities)){network=value;capabilities=next;changed(run);}});
   }
  };
  try{manager.registerDefaultNetworkCallback(callback);}
  catch(RuntimeException unavailable){callback=null;manager=null;++generation;}
 }
 private static void changed(int run){if(run!=generation||callback==null)return;main.removeCallbacks(notify);main.postDelayed(notify,400);}
 static void refresh(){changed(generation);}
 static void stop(Object owner){
  owners.remove(owner);
  if(!owners.isEmpty())return;
  ++generation;main.removeCallbacks(notify);
  if(manager!=null&&callback!=null)try{manager.unregisterNetworkCallback(callback);}catch(RuntimeException ignored){}
  callback=null;manager=null;
 }
}
