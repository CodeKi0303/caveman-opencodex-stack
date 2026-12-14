// Native host for the upstream OpenCodex dashboard. There is no HTTP listener.
// Only the desktop process handles the private credential, over an anonymous pipe.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Net;
using System.Net.Security;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

internal sealed class Dashboard : Form {
    const string VirtualOrigin = "https://opencodex.caveman.invalid";
    const int Max = 24 * 1024 * 1024;
    readonly Uri server;
    readonly byte[] pin;
    readonly string credential;
    readonly WebView2 view = new WebView2();
    readonly Label status = new Label();
    readonly Timer expiry = new Timer();
    readonly string profile;
    bool expired;
    sealed class Reply {
        public int Code;
        public string Headers;
        public byte[] Bytes;
    }
    Dashboard(Uri target,byte[] fingerprint,string key,int parent) {
        server=target; pin=fingerprint; credential=key;
        profile=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Caveman","Dashboard","WebView");
        Text="OpenCodex  ·  "+server.Authority;
        StartPosition=FormStartPosition.CenterScreen;
        Size=new Size(Math.Min(Screen.PrimaryScreen.WorkingArea.Width-22,1340),
            Math.Min(Screen.PrimaryScreen.WorkingArea.Height-26,895));
        MinimumSize=new Size(740,520);
        BackColor=Color.White;
        var bar=new Panel{Dock=DockStyle.Top,Height=40,BackColor=Color.FromArgb(238,244,246)};
        status.Dock=DockStyle.Fill;
        status.TextAlign=ContentAlignment.MiddleLeft;
        status.Font=new Font("Malgun Gothic",9,FontStyle.Regular);
        status.ForeColor=Color.FromArgb(19,61,58);
        status.Text="    OpenCodex    ·    "+server.Authority+"    ·    연결 중";
        var reload=new Button{Text="새로고침",Dock=DockStyle.Right,Width=98,FlatStyle=FlatStyle.Flat};
        reload.FlatAppearance.BorderSize=0;
        reload.Click+=delegate {if(view.CoreWebView2!=null) view.CoreWebView2.Reload();};
        bar.Controls.Add(status);bar.Controls.Add(reload);
        view.Dock=DockStyle.Fill;
        Controls.Add(view);Controls.Add(bar);
        var deadline=DateTime.UtcNow.AddHours(8);
        expiry.Interval=2500;
        expiry.Tick+=delegate{
            bool complete=DateTime.UtcNow>=deadline;
            try {using (var app=System.Diagnostics.Process.GetProcessById(parent)){complete|=app.HasExited;}}
            catch {complete=true;}
            if(complete){expired=true;Close();}
        };
        expiry.Start();
        Shown+=async delegate {
            try {await LoadDashboard();}
            catch {status.Text="    OpenCodex 창을 열 수 없습니다. Microsoft Edge WebView2 런타임을 확인하세요.";}
        };
        FormClosed+=delegate{
            expired=true;expiry.Stop();expiry.Dispose();
            if(view.CoreWebView2!=null) view.CoreWebView2.Stop();
            view.Dispose();
        };
    }
    static bool LocalUrl(string address) {
        Uri u;
        return Uri.TryCreate(address,UriKind.Absolute,out u) &&
            u.GetLeftPart(UriPartial.Authority)==VirtualOrigin && u.UserInfo.Length==0;
    }
    async Task LoadDashboard() {
        var opt=new CoreWebView2EnvironmentOptions();
        opt.AllowSingleSignOnUsingOSPrimaryAccount=false;
        var env=await CoreWebView2Environment.CreateAsync(null,profile,opt);
        var options=env.CreateCoreWebView2ControllerOptions();
        options.IsInPrivateModeEnabled=true;
        await view.EnsureCoreWebView2Async(env,options);
        var core=view.CoreWebView2;
        core.Settings.AreDevToolsEnabled=false;
        core.Settings.IsWebMessageEnabled=false;
        core.Settings.AreHostObjectsAllowed=false;
        core.Settings.IsPasswordAutosaveEnabled=false;
        core.Settings.IsGeneralAutofillEnabled=false;
        core.Settings.AreDefaultContextMenusEnabled=false;
        core.Settings.IsStatusBarEnabled=false;
        core.Settings.IsBuiltInErrorPageEnabled=false;
        core.NavigationStarting+=(s,e)=>{if(!LocalUrl(e.Uri))e.Cancel=true;};
        core.FrameNavigationStarting+=(s,e)=>{if(!LocalUrl(e.Uri))e.Cancel=true;};
        core.NewWindowRequested+=(s,e)=>{e.Handled=true;};
        core.PermissionRequested+=(s,e)=>{e.State=CoreWebView2PermissionState.Deny;};
        core.DownloadStarting+=(s,e)=>{e.Cancel=true;};
        core.AddWebResourceRequestedFilter("*",CoreWebView2WebResourceContext.All,
            CoreWebView2WebResourceRequestSourceKinds.All);
        core.WebResourceRequested+=Relay;
        core.Navigate(VirtualOrigin+"/");
    }
    bool MatchServer(object sender,X509Certificate cert,X509Chain chain,SslPolicyErrors errors) {
        if(cert==null || (errors & ~SslPolicyErrors.RemoteCertificateChainErrors)!=0)return false;
        using(var x=new X509Certificate2(cert))
        using(var sha=SHA256.Create()){
            if(x.NotAfter.ToUniversalTime()<=DateTime.UtcNow || x.NotBefore.ToUniversalTime()>DateTime.UtcNow)return false;
            var hash=sha.ComputeHash(x.RawData);
            int differ=0;
            for(int i=0;i<hash.Length;i++)differ|=hash[i]^pin[i];
            return differ==0;
        }
    }
    static byte[] ReadBounded(Stream stream) {
        using(var data=new MemoryStream()){
            var block=new byte[32768];
            if(stream!=null){
                int n;
                while((n=stream.Read(block,0,block.Length))>0){
                    if(data.Length+n>Max)throw new InvalidDataException();
                    data.Write(block,0,n);
                }
            }
            return data.ToArray();
        }
    }
    Reply Fetch(Uri uri,string method,Dictionary<string,string> headers,byte[] body) {
        if(expired)throw new InvalidOperationException();
        var dest=new Uri(server, uri.PathAndQuery);
        if(dest.GetLeftPart(UriPartial.Authority)!=server.GetLeftPart(UriPartial.Authority)||
           dest.UserInfo.Length!=0)throw new InvalidOperationException();
        var req=(HttpWebRequest)WebRequest.Create(dest);
        req.Method=method;
        req.AllowAutoRedirect=false; req.Proxy=null;req.UseDefaultCredentials=false;
        req.ServerCertificateValidationCallback=MatchServer;
        req.Timeout=20000;req.ReadWriteTimeout=20000;
        req.ServicePoint.ConnectionLimit=24;
        req.ServicePoint.Expect100Continue=false;
        req.AutomaticDecompression=DecompressionMethods.None;
        foreach(var p in headers){
            if(p.Key=="Content-Type")req.ContentType=p.Value;
            else if(p.Key=="Accept")req.Accept=p.Value;
            else req.Headers[p.Key]=p.Value;
        }
        req.Headers[HttpRequestHeader.Authorization]="Bearer "+credential;
        if(method!="GET" && method!="HEAD"){
            req.ContentLength=body.Length;
            if(body.Length!=0)using(var stream=req.GetRequestStream())stream.Write(body,0,body.Length);
        }
        HttpWebResponse result;
        try{result=(HttpWebResponse)req.GetResponse();}
        catch(WebException ex){result=ex.Response as HttpWebResponse;if(result==null)throw;}
        using(result){
            var responseHeaders=new StringBuilder("Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n");
            responseHeaders.Append("Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data: blob:; font-src 'self' data:; worker-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'; object-src 'none'\r\n");
            foreach(var h in new[]{"Content-Type","Content-Language","Content-Encoding","ETag","Retry-After","Content-Range","Allow"}){
                string value=result.Headers[h];
                if(!String.IsNullOrEmpty(value) && !value.Contains("\r") && !value.Contains("\n"))
                    responseHeaders.Append(h+": "+value+"\r\n");
            }
            string loc=result.Headers["Location"];
            if(loc!=null && loc.StartsWith("/") && !loc.StartsWith("//") && !loc.Contains("\\") && !loc.Contains("\n") && !loc.Contains("\r"))
                responseHeaders.Append("Location: "+loc+"\r\n");
            using(var resStream=result.GetResponseStream()){
                return new Reply{Code=(int)result.StatusCode, Headers=responseHeaders.ToString(), Bytes=ReadBounded(resStream)};
            }
        }
    }
    static string Header(CoreWebView2WebResourceRequest req,string field){
        return req.Headers.Contains(field)?req.Headers.GetHeader(field):"";
    }
    async void Relay(object sender,CoreWebView2WebResourceRequestedEventArgs e) {
        var wait=e.GetDeferral();
        try {
            var req=e.Request;
            var method=req.Method.ToUpperInvariant();
            var origin=Header(req,"Origin");
            var site=Header(req,"Sec-Fetch-VirtualOrigin");
            if(expired || !LocalUrl(req.Uri) || (origin!="" && origin!=VirtualOrigin) ||
                (site!="" && site!="same-origin" && site!="none") ||
                !Array.Exists(new[]{"GET","HEAD","POST","PUT","PATCH","DELETE"},x=>x==method) ||
                (method!="GET" && method!="HEAD" && origin!=VirtualOrigin)){
                e.Response=view.CoreWebView2.Environment.CreateWebResourceResponse(null,403,"Forbidden","");return;
            }
            var uri=new Uri(req.Uri);
            var hdr=new Dictionary<string,string>();
            foreach(var name in new[]{"Accept","Content-Type","If-Match","If-None-Match","X-OpenCodex-CSRF-Token","X-Requested-With"}){
                var value=Header(req,name);
                if(value!="" && value.Length<4096 && !value.Contains("\r") && !value.Contains("\n"))hdr[name]=value;
            }
            var body=ReadBounded(req.Content);
            var reply=await Task.Run(()=>Fetch(uri,method,hdr,body));
            if(expired || IsDisposed)return;
            if(e.ResourceContext==CoreWebView2WebResourceContext.Document || reply.Code==401 || reply.Code==403 ||
               (method!="GET" && method!="HEAD" && uri.AbsolutePath.StartsWith("/api/"))){
                string state=reply.Code==401?"관리 권한을 확인하세요":reply.Code==403?"접근 거부":
                    reply.Code>=400?"요청 실패":method=="GET"?"인증서 확인 · 연결됨":"요청 처리됨";
                status.Text="    OpenCodex    ·    "+server.Authority+"    ·    "+state+"  ("+reply.Code+")";
            }
            e.Response=view.CoreWebView2.Environment.CreateWebResourceResponse(new MemoryStream(reply.Bytes),
                reply.Code,reply.Code<400?"OK":"Error",reply.Headers);
        } catch (Exception fault) {
            if(!expired && !IsDisposed){
                var web=fault as WebException;
                var why=web!=null ? web.Status.ToString() : fault.GetType().Name;
                status.Text="    대시보드 연결 실패 · "+why+" · 관리 포트, 권한 및 인증서를 확인하세요.";
                e.Response=view.CoreWebView2.Environment.CreateWebResourceResponse(null,502,"Gateway error","");
            }
        } finally {wait.Complete();}
    }
    [STAThread] static void Main(){
        try{
            ServicePointManager.SecurityProtocol=SecurityProtocolType.Tls12;
            string data;
            using(var input=new StreamReader(Console.OpenStandardInput(),Encoding.UTF8)){
                char[] buf=new char[8192];
                var n=input.ReadBlock(buf,0,buf.Length);
                if(n==buf.Length)return;
                data=new string(buf,0,n);
                Array.Clear(buf,0,buf.Length);
            }
            var parts=data.Split('\n');
            if(parts.Length!=4 || parts[2].Length<32 || parts[2].Length>128 || parts[2].Contains("\r"))return;
            var target=new Uri(parts[0]);
            var pin=Convert.FromBase64String(parts[1]);
            IPAddress ip;
            if(target.Scheme!="https" || !IPAddress.TryParse(target.Host,out ip) || target.PathAndQuery!="/" ||
               target.UserInfo.Length!=0 || target.Port<1024 || pin.Length!=32)return;
            var addr=ip.GetAddressBytes();
            if(addr.Length!=4 || !(addr[0]==10 || (addr[0]==192 && addr[1]==168) ||
                  (addr[0]==172 && addr[1]>=16 && addr[1]<=31)))return;
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.Run(new Dashboard(target,pin,parts[2],Int32.Parse(parts[3])));
        }catch{MessageBox.Show("OpenCodex를 열지 못했습니다. 배포 파일과 WebView2 런타임을 확인하세요.","Caveman");}
    }
}
